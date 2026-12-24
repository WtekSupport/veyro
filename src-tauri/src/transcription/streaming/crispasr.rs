use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread::{self, JoinHandle};

use serde::Deserialize;
use tracing::warn;

use crate::audio::resampler::TARGET_SAMPLE_RATE;
use crate::settings::SidecarRuntime;
use crate::transcription::local_sidecar::{granite_model_path, resolve_crispasr_binary};
use crate::transcription::local_stt_model_store::{bundle_ready_for_settings, sidecar_bundle_path};
use crate::transcription::streaming::backend::{StreamingSttBackend, StreamingSttStartOptions};
use crate::transcription::streaming::StreamingSttEvent;

pub struct CrispAsrStreamingBackend {
    child: Option<Child>,
    stdin: Option<ChildStdin>,
    event_rx: Option<Receiver<StreamingSttEvent>>,
    reader_handle: Option<JoinHandle<()>>,
    pending: Vec<StreamingSttEvent>,
}

impl CrispAsrStreamingBackend {
    pub fn new() -> Self {
        Self {
            child: None,
            stdin: None,
            event_rx: None,
            reader_handle: None,
            pending: Vec::new(),
        }
    }

    fn take_down(&mut self) {
        if let Some(mut stdin) = self.stdin.take() {
            let _ = stdin.flush();
        }
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        if let Some(handle) = self.reader_handle.take() {
            let _ = handle.join();
        }
        self.event_rx = None;
        self.pending.clear();
    }
}

impl StreamingSttBackend for CrispAsrStreamingBackend {
    fn start(&mut self, opts: StreamingSttStartOptions) -> Result<(), String> {
        self.stop()?;
        let settings = &opts.settings;
        let variant = settings.local_stt_variant();
        if !bundle_ready_for_settings(settings, variant) {
            return Err("Granite sidecar bundle is not ready".into());
        }
        let bundle_dir = sidecar_bundle_path(settings, variant).map_err(|e| e.to_string())?;
        let runtime = crate::settings::variant_spec(variant)
            .sidecar_runtime
            .ok_or_else(|| "not a sidecar variant".to_string())?;
        if runtime != SidecarRuntime::GraniteCrispAsr {
            return Err("CrispASR streaming requires Granite Speech".into());
        }
        let model = granite_model_path(&bundle_dir, variant)
            .map_err(|e| e.to_string())?;
        let bin = resolve_crispasr_binary(&bundle_dir)
            .ok_or_else(|| "CrispASR binary not found in Granite bundle".to_string())?;

        let silence_ms = opts.final_silence_ms.max(200);
        let mut child = Command::new(&bin)
            .arg("--backend")
            .arg("granite")
            .arg("-m")
            .arg(&model)
            .arg("--stream")
            .arg("--stream-json")
            .arg("--stream-final-on-silence-ms")
            .arg(silence_ms.to_string())
            .current_dir(&bundle_dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("failed to start CrispASR stream: {e}"))?;

        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "CrispASR stdout missing".to_string())?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "CrispASR stdin missing".to_string())?;

        let (event_tx, event_rx) = mpsc::channel();
        let reader = thread::Builder::new()
            .name("crispasr-jsonl".into())
            .spawn(move || read_crispasr_stdout(stdout, event_tx))
            .map_err(|e| e.to_string())?;

        self.child = Some(child);
        self.stdin = Some(stdin);
        self.event_rx = Some(event_rx);
        self.reader_handle = Some(reader);
        Ok(())
    }

    fn push_pcm_f32(&mut self, sample_rate: u32, samples: &[f32]) -> Result<(), String> {
        let stdin = self
            .stdin
            .as_mut()
            .ok_or_else(|| "CrispASR stream not started".to_string())?;
        if sample_rate != TARGET_SAMPLE_RATE {
            return Err(format!(
                "CrispASR streaming expects {TARGET_SAMPLE_RATE} Hz, got {sample_rate}"
            ));
        }
        let mut bytes = Vec::with_capacity(samples.len() * 2);
        for sample in samples {
            let s = (sample.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
            bytes.extend_from_slice(&s.to_le_bytes());
        }
        stdin
            .write_all(&bytes)
            .map_err(|e| format!("CrispASR stdin write failed: {e}"))?;
        Ok(())
    }

    fn poll_events(&mut self) -> Vec<StreamingSttEvent> {
        if let Some(rx) = &self.event_rx {
            while let Ok(event) = rx.try_recv() {
                self.pending.push(event);
            }
        }
        std::mem::take(&mut self.pending)
    }

    fn flush_utterance(&mut self) -> Result<(), String> {
        Ok(())
    }

    fn stop(&mut self) -> Result<(), String> {
        self.take_down();
        Ok(())
    }
}

fn read_crispasr_stdout(stdout: impl std::io::Read + Send + 'static, tx: mpsc::Sender<StreamingSttEvent>) {
    let reader = BufReader::new(stdout);
    for line in reader.lines() {
        let Ok(line) = line else {
            break;
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        match parse_crispasr_jsonl_line(trimmed) {
            Some(event) => {
                if tx.send(event).is_err() {
                    break;
                }
            }
            None => warn!("unrecognized CrispASR JSONL line: {trimmed}"),
        }
    }
}

#[derive(Debug, Deserialize)]
struct CrispJsonLoose {
    #[serde(default)]
    r#type: String,
    #[serde(default)]
    event: String,
    #[serde(default)]
    kind: String,
    #[serde(default)]
    text: String,
    #[serde(default)]
    utterance_id: u32,
    #[serde(default)]
    partial: bool,
    #[serde(default)]
    final_: bool,
    #[serde(default, rename = "final")]
    is_final: bool,
}

pub fn parse_crispasr_jsonl_line(line: &str) -> Option<StreamingSttEvent> {
    let value: CrispJsonLoose = serde_json::from_str(line).ok()?;
    let label = if !value.r#type.is_empty() {
        value.r#type.as_str()
    } else if !value.event.is_empty() {
        value.event.as_str()
    } else {
        value.kind.as_str()
    };
    let text = value.text.trim().to_string();
    if text.is_empty() && label != "silence" {
        return None;
    }
    let utterance_id = value.utterance_id;
    let is_final = value.final_ || value.is_final
        || label.eq_ignore_ascii_case("final")
        || label.eq_ignore_ascii_case("committed");
    let is_partial = value.partial || label.eq_ignore_ascii_case("partial");
    if is_final {
        return Some(StreamingSttEvent::Final { text, utterance_id });
    }
    if is_partial || !label.is_empty() {
        return Some(StreamingSttEvent::Partial { text, utterance_id });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_partial_and_final_lines() {
        let partial = r#"{"type":"partial","text":"hello wo","utterance_id":2}"#;
        match parse_crispasr_jsonl_line(partial).expect("partial") {
            StreamingSttEvent::Partial { text, utterance_id } => {
                assert_eq!(text, "hello wo");
                assert_eq!(utterance_id, 2);
            }
            _ => panic!("expected partial"),
        }
        let fin = r#"{"type":"final","text":"hello world","utterance_id":2}"#;
        match parse_crispasr_jsonl_line(fin).expect("final") {
            StreamingSttEvent::Final { text, .. } => assert_eq!(text, "hello world"),
            _ => panic!("expected final"),
        }
    }
}
