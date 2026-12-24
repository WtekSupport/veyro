//! CPU-only MoE models (gpt-oss 20B) run in a fresh process so ggml never inherits Vulkan
//! from an earlier in-process Qwen/GPU load in the parent.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::SyncSender;
use std::thread::JoinHandle;

use crate::llm::engine::{WorkerCommand, WorkerIpc};
use crate::llm::load_profile::LocalLlmLoadProfile;
use crate::settings::LlmModelKind;
use crate::tools::mcp_voice_console::mcp::process_env::enrich_std_command_path;

pub const LLM_SUBPROCESS_WORKER_ARG: &str = "--veyro-llm-subprocess-worker";

/// Entry point for the isolated worker process (no Tauri).
pub fn child_main() -> ! {
    crate::llm::engine::prepare_llama_process_env_for_model(LlmModelKind::GptOss20b);

    let stdin = BufReader::new(std::io::stdin());
    let mut stdout = std::io::stdout();
    let mut session: Option<crate::llm::engine::LoadedLlmSession> = None;

    for line in stdin.lines() {
        let line = match line {
            Ok(value) => value,
            Err(error) => {
                let _ = write_response(
                    &mut stdout,
                    &WorkerIpc::LoadError {
                        message: format!("stdin read failed: {error}"),
                    },
                );
                break;
            }
        };
        if line.trim().is_empty() {
            continue;
        }

        let request: WorkerIpc = match serde_json::from_str(&line) {
            Ok(value) => value,
            Err(error) => {
                let _ = write_response(
                    &mut stdout,
                    &WorkerIpc::LoadError {
                        message: format!("invalid IPC request: {error}"),
                    },
                );
                continue;
            }
        };

        match request {
            WorkerIpc::Load {
                model_path,
                profile,
                use_gpu,
            } => {
                let path = PathBuf::from(model_path);
                let prefer_gpu = use_gpu && !profile.cpu_only_load && profile.n_gpu_layers > 0;
                match crate::llm::engine::build_rewrite_session(&path, profile, prefer_gpu) {
                    Ok(loaded) => {
                        session = Some(loaded);
                        let _ = write_response(&mut stdout, &WorkerIpc::Ready);
                    }
                    Err(message) => {
                        let _ = write_response(&mut stdout, &WorkerIpc::LoadError { message });
                    }
                }
            }
            WorkerIpc::Complete {
                system,
                user,
                params,
            } => {
                let response = match session.as_mut() {
                    Some(session) => {
                        match crate::llm::engine::run_completion(session, &system, &user, params) {
                            Ok(text) => WorkerIpc::CompleteResult {
                                text: Some(text),
                                error: None,
                            },
                            Err(error) => WorkerIpc::CompleteResult {
                                text: None,
                                error: Some(error),
                            },
                        }
                    }
                    None => WorkerIpc::CompleteResult {
                        text: None,
                        error: Some("LLM worker session not loaded".to_string()),
                    },
                };
                let _ = write_response(&mut stdout, &response);
            }
            WorkerIpc::Shutdown => {
                let _ = write_response(&mut stdout, &WorkerIpc::ShutdownAck);
                break;
            }
            WorkerIpc::Ready
            | WorkerIpc::LoadError { .. }
            | WorkerIpc::CompleteResult { .. }
            | WorkerIpc::ShutdownAck => {
                let _ = write_response(
                    &mut stdout,
                    &WorkerIpc::LoadError {
                        message: "unexpected IPC op in worker".to_string(),
                    },
                );
            }
        }
    }

    std::process::exit(0);
}

pub(crate) fn spawn_bridge(
    model_path: PathBuf,
    profile: LocalLlmLoadProfile,
    use_gpu: bool,
    ready_tx: SyncSender<Result<(), String>>,
) -> Result<(crossbeam_channel::Sender<WorkerCommand>, JoinHandle<()>), String> {
    let exe = std::env::current_exe().map_err(|error| error.to_string())?;
    let mut command = Command::new(exe);
    command.arg(LLM_SUBPROCESS_WORKER_ARG);
    command.stdin(Stdio::piped());
    command.stdout(Stdio::piped());
    command.stderr(Stdio::null());
    enrich_std_command_path(&mut command);
    command.env("GGML_DISABLE_VULKAN", "1");
    command.env("GGML_VK_DISABLE_HOST_VISIBLE_VIDMEM", "1");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }

    let mut child = command
        .spawn()
        .map_err(|error| format!("failed to spawn LLM subprocess worker: {error}"))?;

    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| "LLM worker stdin missing".to_string())?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "LLM worker stdout missing".to_string())?;

    let (tx, rx) = crossbeam_channel::unbounded();
    let join = std::thread::Builder::new()
        .name("veyro-llm-ipc".into())
        .spawn(move || bridge_main(rx, child, stdin, stdout, model_path, profile, use_gpu, ready_tx))
        .map_err(|error| format!("failed to spawn LLM IPC bridge: {error}"))?;

    Ok((tx, join))
}

fn bridge_main(
    rx: crossbeam_channel::Receiver<WorkerCommand>,
    mut child: Child,
    mut stdin: std::process::ChildStdin,
    stdout: std::process::ChildStdout,
    model_path: PathBuf,
    profile: LocalLlmLoadProfile,
    use_gpu: bool,
    ready_tx: SyncSender<Result<(), String>>,
) {
    let mut stdout = BufReader::new(stdout);

    let load = WorkerIpc::Load {
        model_path: model_path.display().to_string(),
        profile,
        use_gpu,
    };
    let load_result = write_request(&mut stdin, &load)
        .and_then(|()| read_response(&mut stdout))
        .map_err(|error| error.to_string());

    match load_result {
        Ok(WorkerIpc::Ready) => {
            let _ = ready_tx.send(Ok(()));
        }
        Ok(WorkerIpc::LoadError { message }) => {
            let _ = ready_tx.send(Err(message.clone()));
            let _ = child.kill();
            return;
        }
        Ok(other) => {
            let message = format!("unexpected LLM worker IPC during load: {other:?}");
            let _ = ready_tx.send(Err(message.clone()));
            let _ = child.kill();
            return;
        }
        Err(message) => {
            let _ = ready_tx.send(Err(message.clone()));
            let _ = child.kill();
            return;
        }
    }

    while let Ok(command) = rx.recv() {
        match command {
            WorkerCommand::Complete {
                system,
                user,
                params,
                reply,
            } => {
                let result = write_request(
                    &mut stdin,
                    &WorkerIpc::Complete {
                        system,
                        user,
                        params,
                    },
                )
                .and_then(|()| read_response(&mut stdout))
                .map_err(|error| error.to_string())
                .and_then(|response| match response {
                    WorkerIpc::CompleteResult { text, error } => match (text, error) {
                        (Some(text), None) => Ok(text),
                        (None, Some(error)) => Err(error),
                        _ => Err("invalid LLM worker completion IPC".to_string()),
                    },
                    other => Err(format!("unexpected LLM worker IPC: {other:?}")),
                });
                let _ = reply.send(result);
            }
            WorkerCommand::Shutdown { reply } => {
                let _ = write_request(&mut stdin, &WorkerIpc::Shutdown);
                let _ = read_response::<WorkerIpc>(&mut stdout);
                let _ = reply.send(());
                break;
            }
        }
    }

    let _ = child.kill();
    let _ = child.wait();
}

fn write_request(writer: impl Write, message: &WorkerIpc) -> std::io::Result<()> {
    let mut writer = writer;
    serde_json::to_writer(&mut writer, message)?;
    writer.write_all(b"\n")?;
    writer.flush()
}

fn write_response(writer: impl Write, message: &WorkerIpc) -> std::io::Result<()> {
    write_request(writer, message)
}

fn read_response<T: for<'de> serde::Deserialize<'de>>(
    reader: &mut BufReader<impl std::io::Read>,
) -> std::io::Result<T> {
    loop {
        let mut line = String::new();
        reader.read_line(&mut line)?;
        if line.trim().is_empty() {
            continue;
        }
        return serde_json::from_str(line.trim()).map_err(std::io::Error::other);
    }
}
