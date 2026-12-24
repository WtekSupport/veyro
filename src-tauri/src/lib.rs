//! Cross-platform stubs (game input, elevation, etc.) are mostly Windows-only; allow dead code on Linux/macOS CI.
#![cfg_attr(not(windows), allow(dead_code))]

pub mod app;
pub mod audio;
mod deeplink;
mod diagnostics;
mod error;
mod game_input;
mod hwid;
mod hotkey;
mod i18n;
mod ml;
mod notify;
pub mod injection;
mod network;
mod privacy;
pub mod llm;
mod setup;
pub mod settings;
pub mod speech_analysis_models;
pub mod separation;
pub mod text;
pub mod subtitles;
pub mod timed_text;
pub mod transcription;
pub mod word_align;
pub mod diarization;
mod tools;
mod tray;
mod window;
pub mod vad;
pub mod ipc_specta;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use app::activity_log::{ActivityLevel, ActivityLogEntry};
use app::info::{self, AppInfo, ThirdPartyLicense};
use serde_json::json;
use app::context::AppContext;
use app::controller::{AppController, AudioAction};
use app::state::{DiagnosticsSnapshot, StatusSnapshot};
use injection::create_injector;
use network::HttpClient;
use llm::model_store as llm_model_store;
use llm::LlmEngine;
use settings::{
    clear_api_key, has_api_key, load_settings, save_api_key, save_settings, AppSettings,
    LlmModelKind, LocalSttModelKind, SettingsPatch, UiMode, WhisperModelKind,
};
use setup::HomemakerLocalSetup;
use text::dictionary::{
    ensure_dictionary_file,
};
use text::skill::{delete_skill, import_skill, list_skills, open_skills_folder, AiSkillInfo};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt};
use tokio_util::sync::CancellationToken;
use tracing::{error, warn};
use transcription::{create_transcriber, model_store};

/// Tokio worker threads use a small default stack on Windows; local ML / tool analysis needs more.
const HEAVY_WORKER_STACK: usize = 16 * 1024 * 1024;

#[cfg(all(windows, feature = "local-llm"))]
fn configure_llm_dll_search(app: &AppHandle) {
    use std::os::windows::ffi::OsStrExt;

    use windows::Win32::System::LibraryLoader::SetDllDirectoryW;

    let Ok(resource_dir) = app.path().resource_dir() else {
        return;
    };
    if !resource_dir.join("llama.dll").is_file() {
        return;
    }

    let mut wide: Vec<u16> = resource_dir.as_os_str().encode_wide().collect();
    wide.push(0);
    unsafe {
        let _ = SetDllDirectoryW(windows::core::PCWSTR(wide.as_ptr()));
    }
}

#[tauri::command]
#[specta::specta]
fn get_status(ctx: tauri::State<'_, Arc<AppContext>>) -> Result<StatusSnapshot, String> {
    ctx.inner()
        .controller
        .try_lock()
        .map(|controller| controller.status())
        .map_err(|_| "application is busy, try again".to_string())
}

pub(crate) fn apply_audio_action(
    ctx: &AppContext,
    app: &AppHandle,
    action: AudioAction,
) -> Result<(), error::AppError> {
    match action {
        AudioAction::None => Ok(()),
        AudioAction::Enable => {
            ctx.runtime.reset_cancel();
            let (source, mode, vad_config) = {
                let controller = ctx
                    .controller
                    .lock()
                    .map_err(|_| error::AppError::Internal("controller lock poisoned".into()))?;
                (
                    audio::CaptureSource::from_settings(controller.settings()),
                    controller.capture_mode(),
                    controller.settings().vad_config(),
                )
            };
            let capture_format = source
                .capture_format()
                .map_err(error::AppError::from)?;
            ctx.set_audio_callbacks_enabled(false);
            let audio_result = {
                let mut audio = ctx
                    .audio
                    .lock()
                    .map_err(|_| error::AppError::Internal("audio lock poisoned".into()))?;
                audio.set_vad_config(vad_config);
                audio
                    .start(source, mode, Some(capture_format))
                    .map_err(error::AppError::from)
            };
            if let Err(error) = audio_result {
                ctx.set_audio_callbacks_enabled(true);
                return Err(error);
            }
            let finish_result = {
                let mut controller = ctx
                    .controller
                    .lock()
                    .map_err(|_| error::AppError::Internal("controller lock poisoned".into()))?;
                controller.finish_audio_action(app, AudioAction::Enable)
            };
            ctx.set_audio_callbacks_enabled(true);
            let result = finish_result;
            if result.is_ok() {
                hotkey::manager::HotkeyManager::register_from_settings(app);
                ctx.record_activity(
                    Some(app),
                    ActivityLevel::Info,
                    "activity.audio.capture_started",
                    json!({ "mode": capture_mode_key(mode) }),
                );
            }
            result
        }
        AudioAction::Disable => {
            ctx.cancel_pending(Some(app));
            ctx.runtime.reset_cancel();
            ctx.set_audio_callbacks_enabled(false);
            let vad_join = {
                let mut audio = ctx
                    .audio
                    .lock()
                    .map_err(|_| error::AppError::Internal("audio lock poisoned".into()))?;
                audio.stop().map_err(error::AppError::from)?
            };
            join_vad_worker(vad_join);
            ctx.set_audio_callbacks_enabled(true);
            let mut controller = ctx
                .controller
                .lock()
                .map_err(|_| error::AppError::Internal("controller lock poisoned".into()))?;
            let result = controller.finish_audio_action(app, AudioAction::Disable);
            if result.is_ok() {
                ctx.record_activity(
                    Some(app),
                    ActivityLevel::Info,
                    "activity.audio.pipeline_stopped",
                    json!({}),
                );
            }
            result
        }
        AudioAction::Restart => {
            if ctx.controller.try_lock().ok().is_some_and(|c| {
                c.is_push_to_talk_active() || crate::game_input::toggle_capture_active()
            }) {
                ctx.reset_ptt_capture_session(Some(app));
            }
            let (source, mode, vad_config) = {
                let controller = ctx
                    .controller
                    .lock()
                    .map_err(|_| error::AppError::Internal("controller lock poisoned".into()))?;
                (
                    audio::CaptureSource::from_settings(controller.settings()),
                    controller.capture_mode(),
                    controller.settings().vad_config(),
                )
            };
            let capture_format = source
                .capture_format()
                .map_err(error::AppError::from)?;
            ctx.set_audio_callbacks_enabled(false);
            let vad_join = {
                let mut audio = ctx
                    .audio
                    .lock()
                    .map_err(|_| error::AppError::Internal("audio lock poisoned".into()))?;
                let stop_join = audio.stop().map_err(error::AppError::from)?;
                audio.set_vad_config(vad_config);
                audio
                    .start(source, mode, Some(capture_format))
                    .map_err(error::AppError::from)?;
                stop_join
            };
            join_vad_worker(vad_join);
            ctx.set_audio_callbacks_enabled(true);
            let mut controller = ctx
                .controller
                .lock()
                .map_err(|_| error::AppError::Internal("controller lock poisoned".into()))?;
            let result = controller.finish_audio_action(app, AudioAction::Restart);
            if result.is_ok() {
                hotkey::manager::HotkeyManager::register_from_settings(app);
                ctx.record_activity(
                    Some(app),
                    ActivityLevel::Info,
                    "activity.audio.pipeline_restarted",
                    json!({ "mode": capture_mode_key(mode) }),
                );
            }
            result
        }
    }
}

fn join_vad_worker(handle: Option<std::thread::JoinHandle<()>>) {
    if let Some(handle) = handle {
        let _ = handle.join();
    }
}

pub(crate) fn spawn_prewarm_local_models_if_enabled(
    ctx: Arc<AppContext>,
    app: Option<AppHandle>,
    settings: AppSettings,
) {
    if settings.prewarm_local_models_at_startup {
        spawn_prewarm_local_models(ctx, app, settings);
    }
}

pub(crate) fn spawn_prewarm_local_models(
    ctx: Arc<AppContext>,
    app: Option<AppHandle>,
    settings: AppSettings,
) {
    let prewarm_stt = crate::app::memory::needs_local_stt(&settings)
        && crate::app::memory::selected_local_stt_ready(&settings);
    let prewarm_llm = crate::llm::model_store::needs_local_llm(&settings);

    if !prewarm_stt && !prewarm_llm {
        return;
    }

    std::thread::Builder::new()
        .name("veyro-model-prewarm".into())
        .stack_size(HEAVY_WORKER_STACK)
        .spawn(move || {
            tauri::async_runtime::block_on(async move {
                if prewarm_stt {
                    match ctx.runtime.prewarm_transcriber().await {
                        Ok(()) => {
                            ctx.record_activity(
                                app.as_ref(),
                                ActivityLevel::Info,
                                "activity.model.prewarm_done",
                                json!({}),
                            );
                        }
                        Err(error) => {
                            tracing::warn!("local STT prewarm failed: {error}");
                            ctx.record_activity(
                                app.as_ref(),
                                ActivityLevel::Warn,
                                "activity.model.prewarm_failed",
                                json!({ "error": error.to_string() }),
                            );
                        }
                    }
                }

                if prewarm_llm {
                    if let Err(error) = LlmEngine::ensure_loaded(&settings, &ctx.llm_engine) {
                        tracing::warn!("local LLM ensure_loaded before prewarm failed: {error}");
                    }
                    let engine = ctx
                        .llm_engine
                        .read()
                        .map(|guard| guard.clone())
                        .unwrap_or_else(|poisoned| poisoned.into_inner().clone());

                    if engine.is_ready() {
                        match engine.prewarm().await {
                            Ok(()) => {
                                ctx.record_activity(
                                    app.as_ref(),
                                    ActivityLevel::Info,
                                    "activity.llm.prewarm_done",
                                    json!({}),
                                );
                            }
                            Err(error) => {
                                tracing::warn!("local LLM prewarm failed: {error}");
                                ctx.record_activity(
                                    app.as_ref(),
                                    ActivityLevel::Warn,
                                    "activity.llm.prewarm_failed",
                                    json!({ "error": error }),
                                );
                            }
                        }
                    }
                }
            });
        })
        .ok();
}

pub(crate) fn spawn_prewarm_microphone(
    ctx: Arc<AppContext>,
    app: Option<AppHandle>,
    source: audio::CaptureSource,
) {
    std::thread::spawn(move || {
        if let Ok(mut audio) = ctx.audio.lock() {
            match audio.prewarm(source) {
                Ok(()) => {
                    if audio.is_capturing() {
                        ctx.record_activity(
                            app.as_ref(),
                            ActivityLevel::Info,
                            "activity.mic.prewarm_vad",
                            json!({}),
                        );
                    }
                }
                Err(error) => {
                    tracing::warn!("microphone prewarm failed: {error}");
                    ctx.record_activity(
                        app.as_ref(),
                        ActivityLevel::Warn,
                        "activity.mic.prewarm_failed",
                        json!({ "error": error.to_string() }),
                    );
                }
            }
        }
    });
}

pub(crate) fn apply_ptt_active(
    ctx: &AppContext,
    app: &AppHandle,
    active: bool,
) -> Result<bool, error::AppError> {
    if active {
        ctx.runtime.reset_cancel();
        ctx.begin_dictation_session(app);
        let _audio_callbacks = ctx.pause_audio_callbacks();
        let vad_join = {
            let mut audio = ctx
                .audio
                .lock()
                .map_err(|_| error::AppError::Internal("audio lock poisoned".into()))?;
            audio
                .set_ptt_active(true)
                .map_err(error::AppError::from)?
        };
        join_vad_worker(vad_join);
        drop(_audio_callbacks);
        let ai_postprocess = ctx
            .controller
            .try_lock()
            .ok()
            .and_then(|c| c.settings().ai_postprocess_mode());
        if ai_postprocess.is_some() {
            ctx.ptt_postprocess.begin_session();
        }
        if let Ok(audio) = ctx.audio.lock() {
            let ptt_settings = ctx
                .controller
                .try_lock()
                .map(|c| c.settings().clone())
                .unwrap_or_default();
            let segment_on_silence =
                ptt_settings.push_to_talk && !crate::settings::should_use_streaming_stt(&ptt_settings);
            audio.set_ptt_vad_segments_on_silence(segment_on_silence);
        }
        let capture_status = ctx.audio.lock().ok().map(|audio| {
            json!({
                "vad_alive": audio.is_capturing(),
                "stream_active": audio.is_input_stream_active(),
                "mic_level": audio.mic_level(),
            })
        });
        ctx.record_activity(
            Some(app),
            ActivityLevel::Info,
            "activity.ptt.pressed",
            capture_status.clone().unwrap_or_else(|| json!({})),
        );
        if capture_status.is_some_and(|status| {
            status.get("stream_active").and_then(|v| v.as_bool()) != Some(true)
        }) {
            ctx.record_activity(
                Some(app),
                ActivityLevel::Warn,
                "activity.capture.stream_inactive",
                json!({}),
            );
        }
        return Ok(false);
    }

    let flush_rx = {
        let mut audio = ctx
            .audio
            .lock()
            .map_err(|_| error::AppError::Internal("audio lock poisoned".into()))?;
        audio.begin_ptt_release().map_err(error::AppError::from)?
    };

    complete_ptt_release(ctx, app, flush_rx)
}

pub(crate) fn complete_ptt_release(
    ctx: &AppContext,
    app: &AppHandle,
    flush_rx: Option<crossbeam_channel::Receiver<crate::audio::segment::AudioSegment>>,
) -> Result<bool, error::AppError> {
    if ctx.streaming_stt.is_active() {
        let produced = app
            .try_state::<std::sync::Arc<crate::app::context::AppContext>>()
            .map(|state| ctx.streaming_stt.end_utterance_and_drain(app, &state, 800))
            .unwrap_or(false);
        if let Some(state) = app.try_state::<std::sync::Arc<crate::app::context::AppContext>>() {
            ctx.streaming_stt.stop_after_drain(app, &state);
        } else {
            ctx.streaming_stt.stop();
        }
        ctx.sync_streaming_audio_tap();
        if produced {
            return Ok(true);
        }
    }

    let mut flushed = flush_rx.and_then(|rx| {
        let (segment, rx) = crate::audio::pipeline::AudioPipeline::wait_for_ptt_flush(rx);
        if let Ok(mut audio) = ctx.audio.lock() {
            audio.restore_ptt_flush_rx(rx);
        }
        segment
    });

    if flushed.is_none() {
        flushed = ctx
            .audio
            .lock()
            .ok()
            .and_then(|audio| audio.poll_ptt_segment());
    }

    if let Some(segment) = flushed {
        if crate::audio::preprocess::is_silent_segment(&segment) {
            if let Ok(mut audio) = ctx.audio.lock() {
                audio.drain_pending_segments();
            }
            ctx.record_activity(
                Some(app),
                ActivityLevel::Warn,
                "activity.ptt.released_silent",
                json!({ "ms": segment.duration_ms }),
            );
            return Ok(false);
        }

        let settings = match ctx.controller.try_lock() {
            Ok(controller) => controller.settings().clone(),
            Err(_) => {
                warn!("ptt release: controller busy while queueing segment, dropping flushed audio");
                if let Ok(mut audio) = ctx.audio.lock() {
                    audio.drain_pending_segments();
                }
                return Ok(false);
            }
        };

        if settings.requires_api_key_for_transcription() && !has_api_key() {
            ctx.record_activity(
                Some(app),
                ActivityLevel::Error,
                "activity.segment_no_api_key",
                json!({ "ms": segment.duration_ms }),
            );
            return Ok(false);
        }

        ctx.record_activity(
            Some(app),
            ActivityLevel::Info,
            "activity.ptt.released_flushed",
            json!({ "ms": segment.duration_ms }),
        );
        match ctx.runtime.enqueue_segment(
            app.clone(),
            ctx.controller.clone(),
            segment.clone(),
            settings,
        ) {
            crate::app::runtime::EnqueueResult::Ok { .. } => {}
            crate::app::runtime::EnqueueResult::DiskQueueFull => {
                ctx.record_activity(
                    Some(app),
                    ActivityLevel::Error,
                    "activity.segment_queue_disk_full",
                    json!({ "ms": segment.duration_ms }),
                );
                if let Ok(mut audio) = ctx.audio.lock() {
                    audio.drain_pending_segments();
                }
                return Ok(false);
            }
            crate::app::runtime::EnqueueResult::PendingQueueFull => {
                ctx.record_activity(
                    Some(app),
                    ActivityLevel::Warn,
                    "activity.segment_dropped_queue_full",
                    json!({ "ms": segment.duration_ms }),
                );
                if let Ok(mut audio) = ctx.audio.lock() {
                    audio.drain_pending_segments();
                }
                return Ok(false);
            }
            crate::app::runtime::EnqueueResult::QueueClosed => {
                if let Ok(mut audio) = ctx.audio.lock() {
                    audio.drain_pending_segments();
                }
                return Ok(false);
            }
        }
        if let Ok(mut audio) = ctx.audio.lock() {
            audio.drain_pending_segments();
        }
        return Ok(true);
    }

    if let Ok(mut audio) = ctx.audio.lock() {
        audio.drain_pending_segments();
    }

    warn!("ptt release produced no audio segment");
    ctx.record_activity(
        Some(app),
        ActivityLevel::Warn,
        "activity.ptt.released_empty",
        json!({}),
    );
    Ok(false)
}

async fn apply_audio_action_async(
    ctx: Arc<AppContext>,
    app: AppHandle,
    action: AudioAction,
) -> Result<(), error::AppError> {
    if action == AudioAction::None {
        return Ok(());
    }

    tauri::async_runtime::spawn_blocking(move || apply_audio_action(&ctx, &app, action))
        .await
        .map_err(|error| {
            error::AppError::Internal(format!("audio worker task failed: {error}"))
        })?
}

#[tauri::command]
#[specta::specta]
fn get_settings(ctx: tauri::State<'_, Arc<AppContext>>) -> Result<AppSettings, String> {
    ctx.inner()
        .controller
        .try_lock()
        .map(|controller| controller.settings().clone())
        .map_err(|_| "application is busy, try again".to_string())
}

#[tauri::command]
#[specta::specta]
async fn update_settings(
    app: AppHandle,
    ctx: tauri::State<'_, Arc<AppContext>>,
    patch: SettingsPatch,
) -> Result<AppSettings, String> {
    let ctx = ctx.inner().clone();
    let plan = {
        let mut controller = ctx
            .controller
            .lock()
            .map_err(|_| "application controller lock poisoned".to_string())?;
        controller
            .plan_settings_update(patch)
            .map_err(|error| error.to_string())?
    };

    if plan.hotkey_spec_update {
        let hook_ptt_hold =
            plan.settings.push_to_talk && !hotkey::ptt_mode::press_to_toggle(&plan.settings);
        let config = game_input::HotkeyInstallConfig {
            hotkey: plan.settings.global_hotkey.clone(),
            #[cfg(not(windows))]
            game_mode: plan.settings.hotkey_game_mode,
            block_system: plan.settings.effective_hotkey_block_system(),
            ptt_hold: hook_ptt_hold,
        };
        if let Err(error) = game_input::update_config(&app, config) {
            warn!("hotkey spec update failed, re-registering: {error}");
            hotkey::manager::HotkeyManager::register_with_feedback_on_main(
                &app,
                &plan.settings.global_hotkey,
                plan.settings.hotkey_game_mode,
                plan.settings.effective_hotkey_block_system(),
            );
        }
    } else if plan.reregister_hotkey {
        hotkey::manager::HotkeyManager::register_with_feedback_on_main(
            &app,
            &plan.settings.global_hotkey,
            plan.settings.hotkey_game_mode,
            plan.settings.effective_hotkey_block_system(),
        );
    }

    if plan.capslock_ptt_changed {
        if let Err(error) = hotkey::capslock::set_enabled(plan.settings.capslock_ptt) {
            warn!("caps lock remap failed: {error}");
        }
    }

    #[cfg(windows)]
    #[cfg(windows)]
    game_input::hotkey_win::set_ptt_hold(
        plan.settings.push_to_talk && !hotkey::ptt_mode::press_to_toggle(&plan.settings),
    );

    apply_audio_action_async(ctx.clone(), app.clone(), plan.audio_action)
        .await
        .map_err(|error| error.to_string())?;

    if plan.audio_action == AudioAction::None {
        let mut controller = ctx
            .controller
            .lock()
            .map_err(|_| "application controller lock poisoned".to_string())?;
        controller
            .finish_audio_action(&app, AudioAction::None)
            .map_err(|error| error.to_string())?;
    }

    save_settings(&plan.settings).map_err(|error| error.to_string())?;

    let reload_whisper = plan.reload_transcriber;
    let reload_llm = plan.reload_llm_engine;
    let post_audio_action = plan.audio_action;
    let post_settings = plan.settings.clone();
    let background_plan = plan.clone();
    let background_app = app.clone();
    let voice_watch_ctx = ctx.clone();
    tauri::async_runtime::spawn(async move {
        ctx.apply_memory_policy(Some(&background_app), &post_settings, &background_plan)
            .await;

        if reload_whisper {
            ctx.record_activity(
                Some(&background_app),
                ActivityLevel::Info,
                "activity.model.reloaded",
                json!({}),
            );
        }

        if reload_llm {
            ctx.record_activity(
                Some(&background_app),
                ActivityLevel::Info,
                "activity.llm.reloaded",
                json!({}),
            );
        }

        if post_audio_action == AudioAction::None {
            spawn_prewarm_microphone(
                ctx.clone(),
                Some(background_app.clone()),
                audio::CaptureSource::from_settings(&post_settings),
            );
            let model_identity_changed = reload_whisper || reload_llm;
            if !model_identity_changed {
                spawn_prewarm_local_models_if_enabled(
                    ctx.clone(),
                    Some(background_app),
                    post_settings,
                );
            }
        }
    });

    if plan.settings.start_on_boot {
        let _ = app.autolaunch().enable();
    } else {
        let _ = app.autolaunch().disable();
    }

    apply_window_locale(&app, plan.settings.ui_locale);
    window::configure_main_window_for_ui_mode(&app, plan.settings.ui_mode);
    tray::menu::refresh_tray_menu(&app);
    if plan.settings.recording_indicator {
        let overlay_prewarm = app.clone();
        let _ = app.clone().run_on_main_thread(move || {
            window::prewarm_recording_overlay(&overlay_prewarm);
        });
    }
    let _ = app.emit("app://settings-changed", &plan.settings);
    tools::voice_watch::apply_settings_to_voice_watch(&app, voice_watch_ctx, &plan.settings);
    Ok(plan.settings)
}

#[tauri::command]
#[specta::specta]
fn get_homemaker_local_setup(
    ctx: tauri::State<'_, Arc<AppContext>>,
) -> Result<HomemakerLocalSetup, String> {
    let controller = ctx
        .controller
        .try_lock()
        .map_err(|_| "application is busy, try again".to_string())?;
    Ok(setup::get_homemaker_local_setup(controller.settings()))
}

#[tauri::command]
#[specta::specta]
fn get_homemaker_hotkey_presets() -> Vec<String> {
    setup::homemaker_hotkey_presets()
        .iter()
        .map(|preset| (*preset).to_string())
        .collect()
}

#[tauri::command]
#[specta::specta]
async fn recover_engine(
    app: AppHandle,
    ctx: tauri::State<'_, Arc<AppContext>>,
) -> Result<StatusSnapshot, String> {
    let ctx = ctx.inner().clone();
    ctx.cancel_pending(Some(&app));
    ctx.runtime.reset_cancel();

    let action = {
        let mut controller = ctx
            .controller
            .lock()
            .map_err(|_| "application controller lock poisoned".to_string())?;
        controller
            .recover_from_error(&app)
            .map_err(|error| error.to_string())?
    };

    apply_audio_action_async(ctx.clone(), app.clone(), action)
        .await
        .map_err(|error| error.to_string())?;

    let settings = {
        let controller = ctx
            .controller
            .lock()
            .map_err(|_| "application controller lock poisoned".to_string())?;
        controller.settings().clone()
    };
    ctx.reload_transcriber(&settings).await;
    spawn_prewarm_microphone(
        ctx.clone(),
        Some(app.clone()),
        audio::CaptureSource::from_settings(&settings),
    );
    spawn_prewarm_local_models_if_enabled(ctx.clone(), Some(app.clone()), settings.clone());

    ctx.controller
        .lock()
        .map(|controller| controller.status())
        .map_err(|_| "application controller lock poisoned".to_string())
}

#[tauri::command]
#[specta::specta]
fn get_devices() -> Result<Vec<String>, String> {
    audio::list_devices()
        .map(|devices| devices.into_iter().map(|device| device.name).collect())
        .map_err(|error| error.to_string())
}

#[tauri::command]
#[specta::specta]
fn get_loopback_apps() -> audio::LoopbackAppsResponse {
    audio::list_loopback_apps()
}

#[tauri::command]
#[specta::specta]
fn prewarm_microphone(
    app: AppHandle,
    ctx: tauri::State<'_, Arc<AppContext>>,
    device_id: Option<String>,
) -> Result<(), String> {
    let source = {
        let controller = ctx
            .controller
            .lock()
            .map_err(|_| "application controller lock poisoned".to_string())?;
        let mut settings = controller.settings().clone();
        if device_id.is_some() {
            settings.microphone_device = device_id;
            settings.capture_source = audio::CaptureSourceKind::Microphone;
        }
        audio::CaptureSource::from_settings(&settings)
    };
    spawn_prewarm_microphone(ctx.inner().clone(), Some(app), source);
    Ok(())
}

#[tauri::command]
#[specta::specta]
async fn force_unload_local_models(
    app: AppHandle,
    ctx: tauri::State<'_, Arc<AppContext>>,
) -> Result<(), String> {
    let ctx = ctx.inner().clone();
    if ctx.runtime.pending_count() > 0 {
        return Err("models_unload_busy".to_string());
    }
    ctx.force_unload_loaded_models(Some(&app)).await;
    Ok(())
}

#[tauri::command]
#[specta::specta]
fn prewarm_local_models(
    app: AppHandle,
    ctx: tauri::State<'_, Arc<AppContext>>,
) -> Result<(), String> {
    let settings = ctx
        .controller
        .lock()
        .map_err(|_| "application controller lock poisoned".to_string())?
        .settings()
        .clone();
    spawn_prewarm_local_models(ctx.inner().clone(), Some(app), settings);
    Ok(())
}

#[tauri::command]
#[specta::specta]
fn set_api_key(key: String) -> Result<(), String> {
    save_api_key(&key).map_err(|error| error.to_string())
}

#[tauri::command]
#[specta::specta]
fn clear_api_key_command() -> Result<(), String> {
    clear_api_key().map_err(|error| error.to_string())
}

#[tauri::command]
#[specta::specta]
fn has_api_key_command() -> bool {
    has_api_key()
}

#[tauri::command]
#[specta::specta]
fn get_diagnostics(
    app: AppHandle,
    ctx: tauri::State<'_, Arc<AppContext>>,
) -> DiagnosticsSnapshot {
    diagnostics::collect_diagnostics(ctx.inner(), &app)
}

#[tauri::command]
#[specta::specta]
fn ensure_mic_monitor(ctx: tauri::State<'_, Arc<AppContext>>) -> Result<(), String> {
    let inner = ctx.inner();
    let device = {
        let controller = inner
            .controller
            .try_lock()
            .map_err(|_| "application is busy, try again".to_string())?;
        controller.settings().microphone_device.clone()
    };

    let mut audio = inner
        .audio
        .try_lock()
        .map_err(|_| "application is busy, try again".to_string())?;
    audio
        .ensure_level_monitor(device)
        .map_err(|error| error.to_string())
}

#[tauri::command]
#[specta::specta]
fn get_mic_level(ctx: tauri::State<'_, Arc<AppContext>>) -> u32 {
    use crate::audio::level::mic_level_percent;

    mic_level_percent(&ctx.inner().mic_level).min(100)
}

#[derive(serde::Serialize, specta::Type)]
struct MicMonitorSnapshot {
    level_percent: u8,
    speech_active: bool,
    /// True while the capture/VAD pipeline is actually consuming mic audio
    /// (continuous: capturing; PTT: gate open). Idle Status must not show levels.
    vad_active: bool,
    effective_threshold_percent: u8,
    history: Vec<u8>,
}

#[tauri::command]
#[specta::specta]
fn get_mic_monitor_snapshot(ctx: tauri::State<'_, Arc<AppContext>>) -> Result<MicMonitorSnapshot, String> {
    use crate::audio::level::mic_level_percent;

    let ctx = ctx.inner();
    let (push_to_talk, effective_threshold) = {
        let controller = ctx
            .controller
            .try_lock()
            .map_err(|_| "application is busy, try again".to_string())?;
        let settings = controller.settings();
        (
            settings.push_to_talk,
            settings.effective_vad_threshold_percent(),
        )
    };

    let (speech_active, vad_active) = match ctx.audio.try_lock() {
        Ok(audio) => {
            let capturing = audio.is_capturing();
            let vad_active = if push_to_talk {
                capturing && audio.is_ptt_gate_open()
            } else {
                capturing
            };
            (audio.is_speech_active(), vad_active)
        }
        Err(_) => (false, false),
    };

    Ok(MicMonitorSnapshot {
        level_percent: mic_level_percent(&ctx.mic_level).min(100) as u8,
        speech_active,
        vad_active,
        effective_threshold_percent: effective_threshold,
        history: ctx.mic_monitor.history(),
    })
}

#[tauri::command]
#[specta::specta]
async fn calibrate_vad_threshold(
    app: AppHandle,
    ctx: tauri::State<'_, Arc<AppContext>>,
) -> Result<u8, String> {
    let ctx = ctx.inner().clone();
    let device = {
        let controller = ctx
            .controller
            .lock()
            .map_err(|_| "application controller lock poisoned".to_string())?;
        controller.settings().microphone_device.clone()
    };

    {
        let mut audio = ctx
            .audio
            .lock()
            .map_err(|_| "application is busy, try again".to_string())?;
        audio
            .ensure_level_monitor(device)
            .map_err(|error| error.to_string())?;
    }

    ctx.mic_monitor.clear();
    tokio::time::sleep(std::time::Duration::from_millis(2500)).await;

    let samples = ctx.mic_monitor.history();
    let threshold = crate::vad::threshold::compute_auto_threshold_percent(&samples);

    let patch = SettingsPatch {
        vad_threshold_mode: Some(crate::settings::VadThresholdMode::Auto),
        vad_auto_threshold_percent: Some(threshold),
        ..Default::default()
    };

    let plan = {
        let mut controller = ctx
            .controller
            .lock()
            .map_err(|_| "application controller lock poisoned".to_string())?;
        controller
            .plan_settings_update(patch)
            .map_err(|error| error.to_string())?
    };

    apply_audio_action_async(ctx.clone(), app.clone(), plan.audio_action)
        .await
        .map_err(|error| error.to_string())?;

    save_settings(&plan.settings).map_err(|error| error.to_string())?;

    let _ = app.emit("app://settings-changed", &plan.settings);

    Ok(threshold)
}

#[tauri::command]
#[specta::specta]
fn get_activity_log(ctx: tauri::State<'_, Arc<AppContext>>) -> Vec<ActivityLogEntry> {
    ctx.inner().activity_log.snapshot()
}

#[derive(serde::Serialize, specta::Type)]
struct WhisperModelStatus {
    path: String,
    exists: bool,
}

#[tauri::command]
#[specta::specta]
fn get_whisper_model_status(ctx: tauri::State<'_, Arc<AppContext>>) -> Result<WhisperModelStatus, String> {
    let settings = settings_for_models_dir(ctx.inner())?;
    let variant = crate::settings::normalize_variant(crate::settings::LocalSttVariant::new(
        settings.local_stt_family,
        settings.local_stt_quant,
    ));
    let path =
        transcription::local_stt_model_store::resolve_model_bundle(&settings).map_err(|e| e.to_string())?;
    Ok(WhisperModelStatus {
        path: path.display().to_string(),
        exists: transcription::local_stt_model_store::bundle_ready_for_settings(&settings, variant),
    })
}

#[tauri::command]
#[specta::specta]
fn list_transcription_languages() -> Vec<transcription::TranscriptionLanguage> {
    transcription::list_transcription_languages()
}

#[tauri::command]
#[specta::specta]
fn list_whisper_models(ctx: tauri::State<'_, Arc<AppContext>>) -> Result<Vec<model_store::WhisperModelInfo>, String> {
    let settings = ctx
        .inner()
        .controller
        .lock()
        .map_err(|_| "application controller lock poisoned".to_string())?
        .settings()
        .clone();
    model_store::list_models(&settings).map_err(|error| error.to_string())
}

#[tauri::command]
#[specta::specta]
async fn download_whisper_model(
    app: AppHandle,
    ctx: tauri::State<'_, Arc<AppContext>>,
    model: WhisperModelKind,
) -> Result<String, String> {
    use crate::app::events::WHISPER_MODEL_DOWNLOAD_PROGRESS;

    let settings = ctx
        .inner()
        .controller
        .lock()
        .map_err(|_| "application controller lock poisoned".to_string())?
        .settings()
        .clone();

    let http = model_store::download_client().map_err(|error| error.to_string())?;
    ctx.inner().record_activity(
        Some(&app),
        ActivityLevel::Info,
        "activity.model.download_started",
        json!({ "model": model.file_name() }),
    );

    let app_for_progress = app.clone();
    let path = model_store::download_model(&http, &settings, model, |progress| {
        let _ = app_for_progress.emit(WHISPER_MODEL_DOWNLOAD_PROGRESS, progress);
    })
    .await
    .inspect_err(|error| {
        ctx.inner().record_activity(
            Some(&app),
            ActivityLevel::Error,
            "activity.model.download_failed",
            json!({ "error": error.clone() }),
        );
    })?;

    ctx.inner().record_activity(
        Some(&app),
        ActivityLevel::Info,
        "activity.model.download_done",
        json!({ "path": path.display().to_string() }),
    );

    if settings.local_stt_model.whisper_kind() == Some(model) {
        ctx.inner().reload_transcriber(&settings).await;
        spawn_prewarm_local_models(ctx.inner().clone(), Some(app.clone()), settings);
    }

    Ok(path.display().to_string())
}

#[tauri::command]
#[specta::specta]
fn list_local_stt_models(
    ctx: tauri::State<'_, Arc<AppContext>>,
) -> Result<Vec<transcription::local_stt_model_store::LocalSttModelInfo>, String> {
    let settings = settings_for_models_dir(ctx.inner())?;
    transcription::local_stt_model_store::list_models(&settings).map_err(|error| error.to_string())
}

#[tauri::command]
#[specta::specta]
fn list_local_stt_families() -> Vec<transcription::local_stt_model_store::LocalSttFamilyInfo> {
    transcription::local_stt_model_store::list_families()
}

#[tauri::command]
#[specta::specta]
fn stt_family_plate_i18n_key(family: crate::settings::LocalSttFamily) -> String {
    family.plate_i18n_key().to_string()
}

#[tauri::command]
#[specta::specta]
fn local_stt_quant_i18n_key(quant: crate::settings::LocalSttQuant) -> String {
    quant.label_i18n_key().to_string()
}

#[tauri::command]
#[specta::specta]
fn llm_model_plate_i18n_key(kind: LlmModelKind) -> String {
    kind.plate_i18n_key().to_string()
}

#[tauri::command]
#[specta::specta]
fn describe_local_stt_variant(
    ctx: tauri::State<'_, Arc<AppContext>>,
    family: crate::settings::LocalSttFamily,
    quant: crate::settings::LocalSttQuant,
) -> Result<transcription::local_stt_model_store::LocalSttVariantInfo, String> {
    let settings = settings_for_models_dir(ctx.inner())?;
    let variant = crate::settings::normalize_variant(crate::settings::LocalSttVariant::new(
        family, quant,
    ));
    transcription::local_stt_model_store::describe_variant(&settings, variant)
        .map_err(|error| error.to_string())
}

#[tauri::command]
#[specta::specta]
async fn download_local_stt_model(
    app: AppHandle,
    ctx: tauri::State<'_, Arc<AppContext>>,
    model: LocalSttModelKind,
) -> Result<String, String> {
    let variant = crate::settings::migrate_from_legacy_stt_model(model);
    download_local_stt_variant(app, ctx, variant.family, variant.quant).await
}

#[tauri::command]
#[specta::specta]
async fn download_local_stt_variant(
    app: AppHandle,
    ctx: tauri::State<'_, Arc<AppContext>>,
    family: crate::settings::LocalSttFamily,
    quant: crate::settings::LocalSttQuant,
) -> Result<String, String> {
    use crate::app::events::WHISPER_MODEL_DOWNLOAD_PROGRESS;

    let settings = ctx
        .inner()
        .controller
        .lock()
        .map_err(|_| "application controller lock poisoned".to_string())?
        .settings()
        .clone();

    let variant = crate::settings::LocalSttVariant::new(family, quant);
    let http = transcription::local_stt_model_store::download_client_for_stt()
        .map_err(|error| error.to_string())?;
    ctx.inner().record_activity(
        Some(&app),
        ActivityLevel::Info,
        "activity.model.download_started",
        json!({ "model": variant.as_api_id() }),
    );

    let app_for_progress = app.clone();
    let path = transcription::local_stt_model_store::download_model(&http, &settings, variant, |progress| {
        let _ = app_for_progress.emit(WHISPER_MODEL_DOWNLOAD_PROGRESS, progress);
    })
    .await
    .inspect_err(|error| {
        ctx.inner().record_activity(
            Some(&app),
            ActivityLevel::Error,
            "activity.model.download_failed",
            json!({ "error": error.clone() }),
        );
    })?;

    ctx.inner().record_activity(
        Some(&app),
        ActivityLevel::Info,
        "activity.model.download_done",
        json!({ "path": path.display().to_string() }),
    );

    if settings.local_stt_variant() == variant {
        ctx.inner().reload_transcriber(&settings).await;
        spawn_prewarm_local_models(ctx.inner().clone(), Some(app.clone()), settings);
    }

    Ok(path.display().to_string())
}

fn settings_for_models_dir(ctx: &AppContext) -> Result<crate::settings::AppSettings, String> {
    let mut settings = if let Ok(controller) = ctx.controller.try_lock() {
        controller.settings().clone()
    } else {
        crate::settings::load_settings().map_err(|error| error.to_string())?
    };
    settings.repair_local_stt_selection();
    Ok(settings)
}

#[tauri::command]
#[specta::specta]
fn get_whisper_models_dir(ctx: tauri::State<'_, Arc<AppContext>>) -> Result<String, String> {
    let settings = settings_for_models_dir(ctx.inner())?;
    model_store::resolve_models_dir(&settings)
        .map(|path| path.display().to_string())
        .map_err(|error| error.to_string())
}

#[tauri::command]
#[specta::specta]
fn pick_whisper_models_dir() -> Result<Option<String>, String> {
    Ok(rfd::FileDialog::new()
        .pick_folder()
        .map(|path| path.to_string_lossy().to_string()))
}

#[derive(serde::Serialize, specta::Type)]
struct LlmModelStatus {
    path: String,
    exists: bool,
}

#[tauri::command]
#[specta::specta]
fn get_llm_model_status(ctx: tauri::State<'_, Arc<AppContext>>) -> Result<LlmModelStatus, String> {
    let settings = ctx
        .inner()
        .controller
        .lock()
        .map_err(|_| "application controller lock poisoned".to_string())?
        .settings()
        .clone();
    let path = llm_model_store::resolve_model_path(&settings).map_err(|error| error.to_string())?;
    Ok(LlmModelStatus {
        path: path.display().to_string(),
        exists: llm_model_store::model_exists(&path),
    })
}

#[tauri::command]
#[specta::specta]
fn list_llm_models(
    ctx: tauri::State<'_, Arc<AppContext>>,
) -> Result<Vec<llm_model_store::LlmModelInfo>, String> {
    let settings = ctx
        .inner()
        .controller
        .lock()
        .map_err(|_| "application controller lock poisoned".to_string())?
        .settings()
        .clone();
    llm_model_store::list_models(&settings).map_err(|error| error.to_string())
}

#[tauri::command]
#[specta::specta]
async fn download_llm_model(
    app: AppHandle,
    ctx: tauri::State<'_, Arc<AppContext>>,
    model: LlmModelKind,
) -> Result<String, String> {
    use crate::app::events::LLM_MODEL_DOWNLOAD_PROGRESS;
    use crate::settings::UiLocale;

    let settings = ctx
        .inner()
        .controller
        .lock()
        .map_err(|_| "application controller lock poisoned".to_string())?
        .settings()
        .clone();

    if !model.visible_for_ui_locale(settings.ui_locale) {
        return Err(if settings.ui_locale == UiLocale::Ru {
            "model is not available for the current UI locale".to_string()
        } else {
            "Russian-tuned LLM model is only available when the UI locale is Russian".to_string()
        });
    }

    let http = model_store::download_client().map_err(|error| error.to_string())?;
    ctx.inner().record_activity(
        Some(&app),
        ActivityLevel::Info,
        "activity.llm.download_started",
        json!({ "model": model.file_name() }),
    );

    let app_for_progress = app.clone();
    let path = llm_model_store::download_model(&http, &settings, model, |progress| {
        let _ = app_for_progress.emit(LLM_MODEL_DOWNLOAD_PROGRESS, progress);
    })
    .await
    .inspect_err(|error| {
        ctx.inner().record_activity(
            Some(&app),
            ActivityLevel::Error,
            "activity.llm.download_failed",
            json!({ "error": error.clone() }),
        );
    })?;

    ctx.inner().record_activity(
        Some(&app),
        ActivityLevel::Info,
        "activity.llm.download_done",
        json!({ "path": path.display().to_string() }),
    );

    if settings.local_llm_model == model {
        ctx.inner().sync_llm_engine(&settings);
        if crate::app::memory::needs_llm_prewarm(&settings) {
            spawn_prewarm_local_models(ctx.inner().clone(), Some(app.clone()), settings);
        }
    }

    Ok(path.display().to_string())
}

#[tauri::command]
#[specta::specta]
fn get_llm_models_dir(ctx: tauri::State<'_, Arc<AppContext>>) -> Result<String, String> {
    let settings = settings_for_models_dir(ctx.inner())?;
    llm_model_store::resolve_models_dir(&settings)
        .map(|path| path.display().to_string())
        .map_err(|error| error.to_string())
}

#[tauri::command]
#[specta::specta]
fn pick_llm_models_dir() -> Result<Option<String>, String> {
    Ok(rfd::FileDialog::new()
        .pick_folder()
        .map(|path| path.to_string_lossy().to_string()))
}

#[derive(serde::Serialize, specta::Type)]
struct SileroTeModelStatus {
    path: String,
    exists: bool,
    size_mb: u32,
    runtime_ready: bool,
    assets_ready: bool,
    runtime_path: String,
}

#[tauri::command]
#[specta::specta]
fn get_silero_te_model_status(
    ctx: tauri::State<'_, Arc<AppContext>>,
) -> Result<SileroTeModelStatus, String> {
    #[cfg(not(feature = "silero-te"))]
    {
        let _ = ctx;
        return Ok(SileroTeModelStatus {
            path: String::new(),
            exists: false,
            size_mb: 0,
            runtime_ready: false,
            assets_ready: false,
            runtime_path: String::new(),
        });
    }
    #[cfg(feature = "silero-te")]
    {
        let settings = settings_for_models_dir(ctx.inner())?;
        let status = crate::text::silero_te::model_store::status(&settings)
            .map_err(|error| error.to_string())?;
        Ok(SileroTeModelStatus {
            path: status.path,
            exists: status.exists,
            size_mb: status.size_mb,
            runtime_ready: status.runtime_ready,
            assets_ready: status.assets_ready,
            runtime_path: status.runtime_path,
        })
    }
}

#[tauri::command]
#[specta::specta]
async fn download_silero_te_model(
    app: AppHandle,
    ctx: tauri::State<'_, Arc<AppContext>>,
) -> Result<String, String> {
    #[cfg(not(feature = "silero-te"))]
    {
        let _ = (app, ctx);
        return Err("Silero TE is not compiled into this build".to_string());
    }
    #[cfg(feature = "silero-te")]
    {
        let settings = settings_for_models_dir(ctx.inner())?;

        let http = crate::text::silero_te::model_store::download_http_client()
            .map_err(|error| error.to_string())?;
        let app_for_progress = app.clone();
        let mut combined =
            crate::text::silero_te::combined_progress::CombinedSileroTeProgress::new(
                app_for_progress.clone(),
            );

        if !crate::text::silero_te::runtime_store::runtime_ready(&settings) {
            ctx.inner().record_activity(
                Some(&app),
                ActivityLevel::Info,
                "activity.silero_te.runtime_download_started",
                json!({}),
            );
            let _ = crate::text::silero_te::runtime_store::download_runtime(&http, &settings, |progress| {
                if progress.total.is_none()
                    && progress.downloaded > 0
                    && progress.percent.is_none()
                {
                    combined.runtime_installing();
                } else {
                    combined.runtime_zip(progress);
                }
            })
            .await
            .inspect_err(|error| {
                ctx.inner().record_activity(
                    Some(&app),
                    ActivityLevel::Error,
                    "activity.silero_te.runtime_download_failed",
                    json!({ "error": error.clone() }),
                );
            })?;
            ctx.inner().record_activity(
                Some(&app),
                ActivityLevel::Info,
                "activity.silero_te.runtime_download_done",
                json!({}),
            );
        }

        combined.runtime_complete();

        ctx.inner().record_activity(
            Some(&app),
            ActivityLevel::Info,
            "activity.silero_te.download_started",
            json!({}),
        );

        let path = crate::text::silero_te::model_store::download_assets(&http, &settings, |progress| {
            combined.assets(progress);
        })
        .await
        .inspect_err(|error| {
            ctx.inner().record_activity(
                Some(&app),
                ActivityLevel::Error,
                "activity.silero_te.download_failed",
                json!({ "error": error.clone() }),
            );
        })?;

        ctx.inner().record_activity(
            Some(&app),
            ActivityLevel::Info,
            "activity.silero_te.download_done",
            json!({ "path": path.display().to_string() }),
        );

        if let Ok(engine) = crate::text::silero_te::SileroTeEngine::global().lock() {
            engine.unload();
        }

        combined.complete();

        Ok(path.display().to_string())
    }
}

#[derive(serde::Serialize, specta::Type)]
struct SileroVadModelStatus {
    path: String,
    exists: bool,
    size_mb: u32,
}

#[tauri::command]
#[specta::specta]
fn get_diarization_model_status(
    ctx: tauri::State<'_, Arc<AppContext>>,
) -> Result<diarization::DiarizationModelStatus, String> {
    let settings = settings_for_models_dir(ctx.inner())?;
    diarization::status(&settings).map_err(|error| error.to_string())
}

#[tauri::command]
#[specta::specta]
async fn download_diarization_model(
    app: AppHandle,
    ctx: tauri::State<'_, Arc<AppContext>>,
    quality: Option<String>,
) -> Result<String, String> {
    let settings = settings_for_models_dir(ctx.inner())?;
    let tier = match quality.as_deref() {
        Some("accurate") => diarization::DiarizationQuality::Accurate,
        _ => diarization::DiarizationQuality::Fast,
    };
    let model_label = match tier {
        diarization::DiarizationQuality::Accurate => "accurate",
        diarization::DiarizationQuality::Fast => "fast",
    };
    let app_ctx = Arc::clone(ctx.inner());
    app_ctx.record_activity(
        Some(&app),
        ActivityLevel::Info,
        "activity.model.download_started",
        json!({ "model": format!("diarization/{model_label}") }),
    );
    let settings_for_work = settings.clone();
    let app_for_progress = app.clone();
    let quality_for_progress = model_label.to_string();
    let result = tauri::async_runtime::spawn_blocking(move || {
        diarization::model_store::ensure_models_with_progress(&settings_for_work, tier, |progress| {
            app::events::emit_diarization_model_download_progress(
                &app_for_progress,
                app::events::DiarizationModelDownloadProgressPayload {
                    quality: quality_for_progress.clone(),
                    downloaded: progress.downloaded,
                    total: progress.total,
                    percent: progress.percent,
                },
            );
        })
    })
    .await
    .map_err(|error| error.to_string())?;
    match result {
        Ok(path) => {
            app_ctx.record_activity(
                Some(&app),
                ActivityLevel::Info,
                "activity.model.download_done",
                json!({ "path": path.display().to_string() }),
            );
            Ok(path.display().to_string())
        }
        Err(error) => {
            app_ctx.record_activity(
                Some(&app),
                ActivityLevel::Error,
                "activity.model.download_failed",
                json!({ "error": error.clone() }),
            );
            Err(error)
        }
    }
}

#[tauri::command]
#[specta::specta]
fn get_silero_vad_model_status(
    ctx: tauri::State<'_, Arc<AppContext>>,
) -> Result<SileroVadModelStatus, String> {
    #[cfg(not(feature = "vad-silero"))]
    {
        let _ = ctx;
        return Ok(SileroVadModelStatus {
            path: String::new(),
            exists: false,
            size_mb: 0,
        });
    }
    #[cfg(feature = "vad-silero")]
    {
        let settings = settings_for_models_dir(ctx.inner())?;
        let status = crate::vad::silero_model::status(&settings)
            .map_err(|error| error.to_string())?;
        Ok(SileroVadModelStatus {
            path: status.path,
            exists: status.exists,
            size_mb: status.size_mb,
        })
    }
}

#[tauri::command]
#[specta::specta]
async fn download_silero_vad_model(
    app: AppHandle,
    ctx: tauri::State<'_, Arc<AppContext>>,
) -> Result<String, String> {
    #[cfg(not(feature = "vad-silero"))]
    {
        let _ = (app, ctx);
        return Err("Silero VAD is not compiled into this build".to_string());
    }
    #[cfg(feature = "vad-silero")]
    {
        use crate::app::events::SILERO_VAD_DOWNLOAD_PROGRESS;

        let settings = ctx
            .inner()
            .controller
            .lock()
            .map_err(|_| "application controller lock poisoned".to_string())?
            .settings()
            .clone();

        let http = crate::vad::silero_model::download_http_client().map_err(|error| error.to_string())?;
        ctx.inner().record_activity(
            Some(&app),
            ActivityLevel::Info,
            "activity.silero_vad.download_started",
            json!({}),
        );

        let app_for_progress = app.clone();
        let path = crate::vad::silero_model::download_model(&http, &settings, |progress| {
            let _ = app_for_progress.emit(SILERO_VAD_DOWNLOAD_PROGRESS, progress);
        })
        .await
        .inspect_err(|error| {
            ctx.inner().record_activity(
                Some(&app),
                ActivityLevel::Error,
                "activity.silero_vad.download_failed",
                json!({ "error": error.clone() }),
            );
        })?;

        ctx.inner().record_activity(
            Some(&app),
            ActivityLevel::Info,
            "activity.silero_vad.download_done",
            json!({ "path": path.display().to_string() }),
        );

        Ok(path.display().to_string())
    }
}

#[tauri::command]
#[specta::specta]
fn list_ai_skills() -> Result<Vec<AiSkillInfo>, String> {
    list_skills().map_err(|error| error.to_string())
}

#[tauri::command]
#[specta::specta]
fn open_ai_skills_folder() -> Result<(), String> {
    open_skills_folder().map_err(|error| error.to_string())
}

#[tauri::command]
#[specta::specta]
fn import_ai_skill(from_path: String) -> Result<AiSkillInfo, String> {
    import_skill(&from_path).map_err(|error| error.to_string())
}

#[tauri::command]
#[specta::specta]
fn delete_ai_skill(app: AppHandle, filename: String) -> Result<(), String> {
    delete_skill(&filename).map_err(|error| error.to_string())?;
    app::events::emit_skills_changed(&app);
    Ok(())
}

#[tauri::command]
#[specta::specta]
fn get_skill_import_flow_snapshot() -> Option<app::events::SkillImportFlowPayload> {
    deeplink::get_skill_import_flow_snapshot()
}

#[tauri::command]
#[specta::specta]
fn confirm_deeplink_skill_import() -> bool {
    deeplink::confirm_deeplink_skill_import()
}

#[tauri::command]
#[specta::specta]
fn cancel_deeplink_skill_import(app: AppHandle) {
    deeplink::cancel_deeplink_skill_import(&app);
}

#[tauri::command]
#[specta::specta]
fn skill_import_ui_ready(app: AppHandle) {
    deeplink::replay_skill_import_flow(&app);
}

#[tauri::command]
#[specta::specta]
fn pick_and_import_ai_skill() -> Result<AiSkillInfo, String> {
    let Some(path) = rfd::FileDialog::new()
        .add_filter("Markdown", &["md"])
        .pick_file()
    else {
        return Err("skill_import_cancelled".to_string());
    };
    import_skill(&path.to_string_lossy()).map_err(|error| error.to_string())
}

#[tauri::command]
#[specta::specta]
fn get_app_info() -> AppInfo {
    info::app_info()
}

#[tauri::command]
#[specta::specta]
fn get_third_party_licenses() -> Vec<ThirdPartyLicense> {
    info::third_party_licenses()
}

#[tauri::command]
#[specta::specta]
async fn open_about_window(app: AppHandle) -> Result<(), String> {
    if window::is_initializing(&app) {
        let handle = app.clone();
        window::await_on_main_thread(&app, move || {
            window::show_init_window(&handle);
        })
        .await?;
        return Ok(());
    }

    let handle = app.clone();
    window::await_on_main_thread(&app, move || window::show_about_window(&handle)).await?
}

#[tauri::command]
#[specta::specta]
async fn open_tools_window(app: AppHandle) -> Result<(), String> {
    if window::is_initializing(&app) {
        let handle = app.clone();
        window::await_on_main_thread(&app, move || {
            window::show_init_window(&handle);
        })
        .await?;
        return Ok(());
    }

    let handle = app.clone();
    window::await_on_main_thread(&app, move || window::show_tools_window(&handle)).await?
}

#[tauri::command]
#[specta::specta]
async fn open_voice_files_tool_window(app: AppHandle) -> Result<(), String> {
    let handle = app.clone();
    window::await_on_main_thread(&app, move || window::show_voice_files_tool_window(&handle))
        .await?
}

#[tauri::command]
#[specta::specta]
async fn open_dictation_transcripts_tool_window(app: AppHandle) -> Result<(), String> {
    let handle = app.clone();
    window::await_on_main_thread(&app, move || {
        window::show_dictation_transcripts_tool_window(&handle)
    })
    .await?
}

#[tauri::command]
#[specta::specta]
fn list_dictation_transcripts(
    app: AppHandle,
) -> Vec<crate::tools::dictation_transcripts::TranscriptEntry> {
    if let Some(ctx) = app.try_state::<Arc<AppContext>>() {
        ctx.reconcile_dictation_transcripts(&app);
    }
    crate::tools::dictation_transcripts::list()
}

#[tauri::command]
#[specta::specta]
fn get_dictation_transcript(
    id: String,
) -> Option<crate::tools::dictation_transcripts::TranscriptEntry> {
    crate::tools::dictation_transcripts::get(&id)
}

#[tauri::command]
#[specta::specta]
fn remove_dictation_transcript(
    id: String,
) -> Result<Vec<crate::tools::dictation_transcripts::TranscriptEntry>, String> {
    crate::tools::dictation_transcripts::remove(&id)
}

#[tauri::command]
#[specta::specta]
async fn open_audio_srt_tool_window(app: AppHandle) -> Result<(), String> {
    let handle = app.clone();
    window::await_on_main_thread(&app, move || window::show_audio_srt_tool_window(&handle)).await?
}

#[tauri::command]
#[specta::specta]
async fn open_speech_analysis_tool_window(app: AppHandle) -> Result<(), String> {
    let handle = app.clone();
    window::await_on_main_thread(&app, move || window::show_speech_analysis_tool_window(&handle))
        .await?
}

#[tauri::command]
#[specta::specta]
async fn open_mcp_voice_console_tool_window(app: AppHandle) -> Result<(), String> {
    let handle = app.clone();
    window::await_on_main_thread(&app, move || window::show_mcp_voice_console_tool_window(&handle))
        .await?
}

#[tauri::command]
#[specta::specta]
async fn analyze_speech_analysis_file(
    app: tauri::AppHandle,
    path: String,
    options: Option<tools::SpeechAnalysisOptions>,
    ctx: tauri::State<'_, Arc<AppContext>>,
) -> Result<tools::SpeechAnalysisReport, String> {
    tools::analyze_speech_analysis_file(
        app,
        Arc::clone(ctx.inner()),
        path,
        options.unwrap_or_default(),
    )
    .await
}

#[tauri::command]
#[specta::specta]
fn list_speech_analysis_models(
    ctx: tauri::State<'_, Arc<AppContext>>,
    lang: Option<String>,
) -> Result<Vec<tools::SpeechModelStatusDto>, String> {
    tools::list_speech_analysis_models(ctx, lang)
}

#[tauri::command]
#[specta::specta]
fn speech_analysis_resolve_plan(
    ctx: tauri::State<'_, Arc<AppContext>>,
    lang: Option<String>,
    options: Option<tools::SpeechAnalysisOptions>,
) -> Result<tools::SpeechAnalysisPlan, String> {
    tools::speech_analysis_resolve_plan(ctx, lang, options)
}

#[tauri::command]
#[specta::specta]
async fn speech_analysis_ensure_models(
    app: tauri::AppHandle,
    ctx: tauri::State<'_, Arc<AppContext>>,
    plan: tools::SpeechAnalysisPlan,
    path_key: String,
) -> Result<(), String> {
    tools::speech_analysis_ensure_models(app, ctx, plan, path_key).await
}

#[tauri::command]
#[specta::specta]
fn speech_analysis_load_disk_cache(
    ctx: tauri::State<'_, Arc<AppContext>>,
    path_key: String,
) -> Result<Option<tools::SpeechAnalysisReport>, String> {
    tools::speech_analysis_load_disk_cache(ctx, path_key)
}

#[tauri::command]
#[specta::specta]
fn list_speech_analysis_speaker_profiles() -> Vec<tools::SpeakerProfileSummary> {
    tools::list_speech_analysis_speaker_profiles()
}

#[tauri::command]
#[specta::specta]
fn create_speech_analysis_speaker_profile(
    label: String,
) -> Result<tools::SpeakerProfileSummary, String> {
    tools::create_speech_analysis_speaker_profile(label)
}

#[tauri::command]
#[specta::specta]
fn list_speech_analysis_tongue_twisters() -> Vec<tools::TongueTwisterPreset> {
    tools::list_speech_analysis_tongue_twisters()
}

#[tauri::command]
#[specta::specta]
fn pick_speech_analysis_save_path(
    default_name: String,
    extension: String,
) -> Result<Option<String>, String> {
    Ok(tools::pick_export_path(&default_name, &extension)?
        .map(|path| path.to_string_lossy().into_owned()))
}

#[tauri::command]
#[specta::specta]
fn export_speech_analysis_report(
    path: String,
    report: tools::SpeechAnalysisReport,
    format: String,
) -> Result<(), String> {
    let path_buf = std::path::PathBuf::from(path);
    match format.as_str() {
        "md" => tools::export_markdown(&path_buf, &report),
        other => Err(format!("unsupported export format: {other}")),
    }
}

#[tauri::command]
#[specta::specta]
fn pick_voice_files() -> Result<Vec<String>, String> {
    Ok(rfd::FileDialog::new()
        .add_filter(
            "Audio",
            &["wav", "mp3", "ogg", "flac", "m4a", "aac", "wma", "opus"],
        )
        .pick_files()
        .map(|paths| {
            paths
                .into_iter()
                .map(|path| path.to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default())
}

#[tauri::command]
#[specta::specta]
async fn transcribe_voice_file(
    app: tauri::AppHandle,
    path: String,
    options: Option<tools::VoiceFileOptions>,
    ctx: tauri::State<'_, Arc<AppContext>>,
) -> Result<tools::VoiceFileTranscriptionResult, String> {
    tools::transcribe_voice_file(
        app,
        Arc::clone(ctx.inner()),
        path,
        options.unwrap_or_default(),
    )
    .await
}

#[tauri::command]
#[specta::specta]
fn enqueue_voice_file(
    app: AppHandle,
    ctx: tauri::State<'_, Arc<AppContext>>,
    paths: Vec<String>,
    source: Option<String>,
    stt_language_override: Option<String>,
) -> Result<Vec<tools::voice_watch::VoiceJob>, String> {
    let source = match source.as_deref() {
        Some("auto-watch") => tools::voice_watch::VoiceJobSource::AutoWatch,
        _ => tools::voice_watch::VoiceJobSource::Manual,
    };
    let meta = tools::voice_watch::VoiceJobMeta {
        source,
        messenger: None,
        appeared_at_ms: None,
        content_sha256: None,
        stt_language_override,
    };
    tools::voice_watch::enqueue_paths(&app, Arc::clone(ctx.inner()), paths, meta)
}

#[tauri::command]
#[specta::specta]
fn register_voice_index_paths(
    app: AppHandle,
    paths: Vec<String>,
) -> Result<Vec<tools::voice_watch::HistoryEntry>, String> {
    tools::voice_watch::register_index_paths(&app, paths)
}

#[tauri::command]
#[specta::specta]
fn get_voice_queue() -> tools::voice_watch::VoiceQueueSnapshot {
    tools::voice_watch::get_queue_snapshot()
}

#[tauri::command]
#[specta::specta]
fn list_voice_history() -> Vec<tools::voice_watch::HistoryEntry> {
    tools::voice_watch::list_history()
}

#[tauri::command]
#[specta::specta]
fn clear_voice_history() -> Result<(), String> {
    tools::voice_watch::clear_history()
}

#[tauri::command]
#[specta::specta]
fn delete_voice_history_entry(id: String) -> Result<Vec<tools::voice_watch::HistoryEntry>, String> {
    tools::voice_watch::delete_history_entry(&id)
}

#[tauri::command]
#[specta::specta]
fn remove_voice_index_entry(
    app: AppHandle,
    id: String,
) -> Result<Vec<tools::voice_watch::HistoryEntry>, String> {
    tools::voice_watch::remove_from_index(&app, &id)
}

#[tauri::command]
#[specta::specta]
fn retry_voice_history_entry(
    app: AppHandle,
    ctx: tauri::State<'_, Arc<AppContext>>,
    id: String,
    language: Option<String>,
) -> Result<tools::voice_watch::VoiceJob, String> {
    tools::voice_watch::retry_history_entry(&app, Arc::clone(ctx.inner()), &id, language)
}

#[tauri::command]
#[specta::specta]
fn get_voice_watch_presets() -> Vec<tools::voice_watch::VoiceWatchPreset> {
    tools::voice_watch::list_presets()
}

#[tauri::command]
#[specta::specta]
fn get_voice_watch_status(
    ctx: tauri::State<'_, Arc<AppContext>>,
) -> Result<tools::voice_watch::VoiceWatchStatus, String> {
    let settings = ctx
        .controller
        .lock()
        .map_err(|_| "controller lock poisoned".to_string())?
        .settings()
        .voice_watch
        .clone();
    Ok(tools::voice_watch::voice_watch_runtime().status(&settings))
}

#[tauri::command]
#[specta::specta]
fn voice_watch_set_enabled(
    app: AppHandle,
    ctx: tauri::State<'_, Arc<AppContext>>,
    enabled: bool,
) -> Result<AppSettings, String> {
    tools::voice_watch::voice_watch_set_enabled(&app, Arc::clone(ctx.inner()), enabled)
}

#[tauri::command]
#[specta::specta]
fn pick_voice_watch_folder() -> Result<Option<String>, String> {
    Ok(rfd::FileDialog::new()
        .set_title("Select folder to watch")
        .pick_folder()
        .map(|p| p.to_string_lossy().to_string()))
}

#[tauri::command]
#[specta::specta]
fn reveal_voice_source(path: String) -> Result<(), String> {
    let path = std::path::PathBuf::from(path.trim());
    if !path.exists() {
        return Err("tools.voiceWatch.fileMissing".to_string());
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        std::process::Command::new("explorer")
            .arg(format!("/select,{}", path.to_string_lossy()))
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| e.to_string())?;
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .args(["-R", &path.to_string_lossy()])
            .spawn()
            .map_err(|e| e.to_string())?;
        return Ok(());
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        if let Some(parent) = path.parent() {
            std::process::Command::new("xdg-open")
                .arg(parent)
                .spawn()
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}

#[tauri::command]
#[specta::specta]
fn pick_voice_docx_save_path(default_name: String) -> Result<Option<String>, String> {
    Ok(rfd::FileDialog::new()
        .set_file_name(&default_name)
        .add_filter("Word document", &["docx"])
        .save_file()
        .map(|path| path.to_string_lossy().into_owned()))
}

#[tauri::command]
#[specta::specta]
fn save_voice_result_docx(path: String, text: String) -> Result<(), String> {
    let path = std::path::PathBuf::from(path.trim());
    if path.as_os_str().is_empty() {
        return Err("tools.voiceFiles.invalidPath".to_string());
    }
    tools::docx_export::write_plain_docx(&path, &text)
}

#[tauri::command]
#[specta::specta]
fn voice_watch_uses_cloud(
    ctx: tauri::State<'_, Arc<AppContext>>,
) -> Result<bool, String> {
    let settings = ctx
        .controller
        .lock()
        .map_err(|_| "controller lock poisoned".to_string())?
        .settings()
        .clone();
    Ok(tools::voice_watch::is_cloud_provider_active(&settings))
}

#[tauri::command]
#[specta::specta]
fn get_subtitle_stt_capability(
    ctx: tauri::State<'_, Arc<AppContext>>,
) -> Result<tools::SubtitleSttCapability, String> {
    let settings = ctx
        .controller
        .lock()
        .map_err(|_| "application controller lock poisoned".to_string())?
        .settings()
        .clone();
    Ok(tools::subtitle_stt_capability(&settings))
}

#[derive(serde::Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
struct LocalSttStreamingCapabilitySnapshot {
    enabled: bool,
    variant_supports_streaming: bool,
    session_active: bool,
}

#[tauri::command]
#[specta::specta]
fn get_local_stt_streaming_capability(
    ctx: tauri::State<'_, Arc<AppContext>>,
) -> Result<LocalSttStreamingCapabilitySnapshot, String> {
    let settings = ctx
        .controller
        .lock()
        .map_err(|_| "application controller lock poisoned".to_string())?
        .settings()
        .clone();
    Ok(LocalSttStreamingCapabilitySnapshot {
        enabled: settings.streaming_stt_enabled,
        variant_supports_streaming: crate::settings::variant_supports_native_streaming(
            settings.local_stt_variant(),
        ),
        session_active: ctx.streaming_stt.is_active(),
    })
}

#[tauri::command]
#[specta::specta]
async fn transcribe_audio_to_srt(
    app: tauri::AppHandle,
    path: String,
    options: tools::AudioToSrtOptions,
    ctx: tauri::State<'_, Arc<AppContext>>,
) -> Result<tools::AudioToSrtResult, String> {
    tools::transcribe_audio_to_srt(app, Arc::clone(ctx.inner()), path, options).await
}

#[derive(serde::Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
struct VocalSeparatorCapability {
    available: bool,
}

#[tauri::command]
#[specta::specta]
fn get_vocal_separator_capability() -> VocalSeparatorCapability {
    VocalSeparatorCapability {
        available: cfg!(feature = "local-separation"),
    }
}

#[tauri::command]
#[specta::specta]
async fn open_vocal_separator_tool_window(app: AppHandle) -> Result<(), String> {
    let handle = app.clone();
    window::await_on_main_thread(&app, move || {
        window::show_vocal_separator_tool_window(&handle)
    })
    .await?
}

#[cfg(feature = "local-separation")]
#[tauri::command]
#[specta::specta]
async fn separate_vocal_file(
    app: tauri::AppHandle,
    path: String,
    options: Option<tools::VocalSeparatorInvokeOptions>,
    ctx: tauri::State<'_, Arc<AppContext>>,
) -> Result<tools::VocalSeparatorResult, String> {
    tools::separate_vocal_file(
        app,
        Arc::clone(ctx.inner()),
        path,
        options.unwrap_or_default(),
    )
    .await
}

#[cfg(not(feature = "local-separation"))]
#[tauri::command]
#[specta::specta]
async fn separate_vocal_file(
    _app: tauri::AppHandle,
    _path: String,
    _options: Option<tools::VocalSeparatorInvokeOptions>,
    _ctx: tauri::State<'_, Arc<AppContext>>,
) -> Result<tools::VocalSeparatorResult, String> {
    Err("tools.vocalSeparator.unavailable".to_string())
}

#[cfg(feature = "local-separation")]
#[tauri::command]
#[specta::specta]
async fn split_instrumental_further(
    app: tauri::AppHandle,
    path: String,
    options: Option<tools::VocalSeparatorInvokeOptions>,
    ctx: tauri::State<'_, Arc<AppContext>>,
) -> Result<tools::SplitInstrumentalResult, String> {
    tools::split_instrumental_further(
        app,
        Arc::clone(ctx.inner()),
        path,
        options.unwrap_or_default(),
    )
    .await
}

#[cfg(not(feature = "local-separation"))]
#[tauri::command]
#[specta::specta]
async fn split_instrumental_further(
    app: tauri::AppHandle,
    path: String,
    options: Option<tools::VocalSeparatorInvokeOptions>,
    ctx: tauri::State<'_, Arc<AppContext>>,
) -> Result<tools::SplitInstrumentalResult, String> {
    tools::split_instrumental_further(
        app,
        Arc::clone(ctx.inner()),
        path,
        options.unwrap_or_default(),
    )
    .await
}

#[cfg(feature = "local-separation")]
#[tauri::command]
#[specta::specta]
fn get_separation_models_status(
    ctx: tauri::State<'_, Arc<AppContext>>,
) -> Result<Vec<separation::SeparationModelStatus>, String> {
    let settings = ctx
        .controller
        .lock()
        .map_err(|_| "application controller lock poisoned".to_string())?
        .settings()
        .clone();
    separation::model_store::list_status(&settings).map_err(|error| error.to_string())
}

#[cfg(not(feature = "local-separation"))]
#[tauri::command]
#[specta::specta]
fn get_separation_models_status() -> Result<Vec<separation::SeparationModelStatus>, String> {
    Err("tools.vocalSeparator.unavailable".to_string())
}

#[tauri::command]
#[specta::specta]
fn pick_vocal_separator_output_dir() -> Result<Option<String>, String> {
    Ok(rfd::FileDialog::new()
        .pick_folder()
        .map(|path| path.to_string_lossy().into_owned()))
}

#[cfg(feature = "local-separation")]
#[tauri::command]
#[specta::specta]
async fn download_separation_model(
    app: AppHandle,
    profile: settings::VocalSeparatorProfile,
    ctx: tauri::State<'_, Arc<AppContext>>,
) -> Result<String, String> {
    let settings = ctx
        .controller
        .lock()
        .map_err(|_| "application controller lock poisoned".to_string())?
        .settings()
        .clone();

    ctx.inner().record_activity(
        Some(&app),
        ActivityLevel::Info,
        "activity.model.download_started",
        json!({ "model": format!("separation/{}", profile.as_str()) }),
    );

    let app_handle = app.clone();
    let path = separation::model_store::download_model(&settings, profile, move |progress| {
        app::events::emit_separation_model_download_progress(
            &app_handle,
            app::events::SeparationModelDownloadProgressPayload {
                profile,
                downloaded: progress.downloaded,
                total: progress.total,
                percent: progress.percent,
            },
        );
    })
    .await
    .inspect_err(|error| {
        ctx.inner().record_activity(
            Some(&app),
            ActivityLevel::Error,
            "activity.model.download_failed",
            json!({ "error": error.clone() }),
        );
    })?;

    ctx.inner().record_activity(
        Some(&app),
        ActivityLevel::Info,
        "activity.model.download_done",
        json!({ "path": path.display().to_string() }),
    );

    Ok(path.display().to_string())
}

#[cfg(not(feature = "local-separation"))]
#[tauri::command]
#[specta::specta]
async fn download_separation_model(
    _app: AppHandle,
    _profile: settings::VocalSeparatorProfile,
) -> Result<String, String> {
    Err("tools.vocalSeparator.unavailable".to_string())
}

#[tauri::command]
#[specta::specta]
fn save_subtitle_file(path: String, content: String, utf8_bom: bool) -> Result<(), String> {
    use std::io::Write;
    let mut file = std::fs::File::create(&path).map_err(|error| error.to_string())?;
    if utf8_bom {
        file.write_all(&[0xEF, 0xBB, 0xBF])
            .map_err(|error| error.to_string())?;
    }
    file.write_all(content.as_bytes())
        .map_err(|error| error.to_string())?;
    Ok(())
}

#[tauri::command]
#[specta::specta]
fn parse_srt_preview(text: String, global_offset_ms: i64) -> Vec<crate::subtitles::SrtPreviewCueDto> {
    crate::subtitles::srt_preview_cues(&text, global_offset_ms)
}

#[tauri::command]
#[specta::specta]
fn pick_subtitle_save_path(default_name: String) -> Result<Option<String>, String> {
    Ok(rfd::FileDialog::new()
        .set_file_name(&default_name)
        .add_filter("SubRip subtitles", &["srt"])
        .add_filter("WebVTT subtitles", &["vtt"])
        .save_file()
        .map(|path| path.to_string_lossy().into_owned()))
}

#[tauri::command]
#[specta::specta]
fn copy_text_to_clipboard(text: String) -> Result<(), String> {
    crate::injection::clipboard::ClipboardGuard::set_text(&text)
        .map_err(|error| error.to_string())
}

#[tauri::command]
#[specta::specta]
fn get_dictionary_path(
    ctx: tauri::State<'_, Arc<AppContext>>,
) -> Result<String, String> {
    let settings = ctx
        .controller
        .lock()
        .map_err(|_| "application controller lock poisoned".to_string())?
        .settings()
        .clone();
    crate::settings::resolve_dictionary_file_path(&settings)
        .map(|path| path.display().to_string())
        .map_err(|error| error.to_string())
}

#[tauri::command]
#[specta::specta]
fn get_data_storage_dir(ctx: tauri::State<'_, Arc<AppContext>>) -> Result<String, String> {
    let settings = ctx
        .controller
        .lock()
        .map_err(|_| "application controller lock poisoned".to_string())?
        .settings()
        .clone();
    crate::settings::resolve_data_storage_root(&settings)
        .map(|path| path.display().to_string())
        .map_err(|error| error.to_string())
}

#[tauri::command]
#[specta::specta]
fn pick_data_storage_dir() -> Result<Option<String>, String> {
    Ok(rfd::FileDialog::new()
        .pick_folder()
        .map(|path| path.to_string_lossy().to_string()))
}

#[tauri::command]
#[specta::specta]
fn open_data_storage_folder(ctx: tauri::State<'_, Arc<AppContext>>) -> Result<(), String> {
    let settings = ctx
        .controller
        .lock()
        .map_err(|_| "application controller lock poisoned".to_string())?
        .settings()
        .clone();
    let root = crate::settings::resolve_data_storage_root(&settings)
        .map_err(|error| error.to_string())?;
    crate::settings::ensure_data_storage_layout(&root).map_err(|error| error.to_string())?;
    crate::text::dictionary::open_folder(&root).map_err(|error| error.to_string())
}

#[tauri::command]
#[specta::specta]
fn open_transcription_dictionary_folder(
    ctx: tauri::State<'_, Arc<AppContext>>,
) -> Result<(), String> {
    open_data_storage_folder(ctx)
}

#[tauri::command]
#[specta::specta]
fn pick_transcription_dictionary() -> Result<Option<String>, String> {
    pick_data_storage_dir()
}

#[tauri::command]
#[specta::specta]
fn clear_activity_log(app: AppHandle, ctx: tauri::State<'_, Arc<AppContext>>) -> Result<(), String> {
    let ctx = ctx.inner();
    ctx.activity_log.clear();
    ctx.record_activity(
        Some(&app),
        ActivityLevel::Info,
        "activity.cleared",
        json!({}),
    );
    Ok(())
}

fn capture_mode_key(mode: crate::audio::capture::CaptureMode) -> &'static str {
    use crate::audio::capture::CaptureMode;
    match mode {
        CaptureMode::PushToTalk => "ptt",
        CaptureMode::Continuous => "continuous",
    }
}

fn apply_window_locale(app: &AppHandle, locale: settings::UiLocale) {
    let app_name = i18n::translate(locale, "app.title", &[]);
    let title = info::main_window_title(&app_name, locale);
    if let Some(window) = app.get_webview_window(window::SETTINGS_WINDOW_LABEL) {
        let _ = window.set_title(&title);
    }
}

static BOOTSTRAP_AFTER_READY: AtomicBool = AtomicBool::new(false);

/// Heavy startup (plugins, audio, WebViews) after the event loop is running so the tray icon can paint.
fn bootstrap_application_after_ready(app: &AppHandle) {
    if BOOTSTRAP_AFTER_READY.swap(true, Ordering::SeqCst) {
        return;
    }

    diagnostics::trace_startup("Ready: bootstrap begin");
    tracing::info!("application bootstrap (post-Ready) starting");

    let Some(context) = app
        .try_state::<Arc<AppContext>>()
        .map(|guard| Arc::clone(guard.inner()))
    else {
        tracing::error!("bootstrap skipped: AppContext missing");
        return;
    };
    let settings = context
        .controller
        .lock()
        .ok()
        .map(|controller| controller.settings().clone())
        .unwrap_or_default();

    diagnostics::start_stats_loop(app.clone());

    #[cfg(desktop)]
    {
        if let Err(error) = app.plugin(tauri_plugin_updater::Builder::new().build()) {
            warn!("updater plugin init failed: {error}");
        }
    }

    #[cfg(all(windows, feature = "local-llm"))]
    configure_llm_dll_search(app);

    #[cfg(feature = "local-separation")]
    {
        veyro_separation::init_runtime();
    }

    #[cfg(any(windows, target_os = "linux"))]
    {
        use tauri_plugin_deep_link::DeepLinkExt;
        if let Err(error) = app.deep_link().register_all() {
            warn!("deep link registration failed: {error}");
        }
    }

    {
        use tauri_plugin_deep_link::DeepLinkExt;
        let deep_link_app = app.clone();
        app.deep_link().on_open_url(move |event| {
            let urls = event
                .urls()
                .iter()
                .map(|url| url.to_string())
                .collect::<Vec<_>>();
            deeplink::handle_skill_import_urls(&deep_link_app, urls);
        });

        let mut startup_urls: Vec<String> =
            deeplink::veyro_urls_from_cli_args(std::env::args().skip(1));
        if let Ok(Some(urls)) = app.deep_link().get_current() {
            startup_urls.extend(urls.iter().map(|url| url.to_string()));
        }
        startup_urls.sort();
        startup_urls.dedup();
        if !startup_urls.is_empty() {
            deeplink::handle_skill_import_urls(app, startup_urls);
        }
    }

    if settings.capslock_ptt {
        if let Err(error) = hotkey::capslock::set_enabled(true) {
            warn!("caps lock remap failed: {error}");
        }
    }

    context.wire_audio_callbacks(app);
    crate::app::model_idle::start_model_idle_watchdog(app.clone(), Arc::clone(&context));
    crate::game_input::report_startup_elevation(app);
    apply_window_locale(app, settings.ui_locale);

    if !crate::llm::model_store::needs_local_llm(&settings) {
        context.sync_llm_engine(&settings);
    }

    if let Ok(resource_dir) = app.path().resource_dir() {
        let _ = text::skill::seed_skills_from_resources(&resource_dir);
    }
    text::skill::start_skills_watcher(app.clone());
    tools::voice_watch::start_voice_watch_runtime(app, Arc::clone(&context));

    {
        let mcp = context.mcp_voice_console.clone();
        let bootstrap_handle = app.clone();
        tauri::async_runtime::spawn(async move {
            if let Err(error) = mcp.bootstrap(&bootstrap_handle).await {
                warn!("mcp voice console bootstrap failed: {error}");
            }
        });
    }

    if settings.start_on_boot {
        let _ = app.autolaunch().enable();
    }

    let ctx = Arc::clone(&context);
    let startup_handle = app.clone();
    let startup_settings = settings.clone();
    std::thread::spawn(move || {
        if let Err(error) = apply_audio_action(&ctx, &startup_handle, AudioAction::Enable) {
            error!("controller startup failed: {error}");
            ctx.record_activity(
                Some(&startup_handle),
                ActivityLevel::Error,
                "activity.audio.startup_failed",
                json!({ "error": error.to_string() }),
            );
            if let Ok(mut controller) = ctx.controller.lock() {
                let locale = controller.settings().ui_locale;
                controller.report_error(&startup_handle, error);
                notify::notify(
                    &startup_handle,
                    &i18n::translate(locale, "app.title", &[]),
                    &controller
                        .status()
                        .last_error
                        .clone()
                        .unwrap_or_default(),
                );
            }
        }

        spawn_prewarm_local_models_if_enabled(ctx, Some(startup_handle), startup_settings);
    });

    tray::menu::refresh_tray_menu(app);

    #[cfg(any(debug_assertions, dev))]
    {
        window::show_settings_window(app);
        let show_after_init = app.clone();
        tauri::async_runtime::spawn(async move {
            for delay_ms in [1500_u64, 4000] {
                tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
                let app = show_after_init.clone();
                let _ = show_after_init.run_on_main_thread(move || {
                    window::show_settings_window(&app);
                });
            }
        });
    }

    if settings.recording_indicator {
        window::prewarm_recording_overlay(app);
    }

    diagnostics::trace_startup("Ready: bootstrap finished");
    tracing::info!("application bootstrap (post-Ready) finished");
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    diagnostics::trace_startup("run: entry");
    deeplink::prepare_windows_deeplink_launch();

    let (mut settings, settings_loaded) = match load_settings() {
        Ok(settings) => (settings, true),
        Err(error) => {
            eprintln!("failed to load settings, using in-memory defaults (config not overwritten): {error}");
            (AppSettings::default(), false)
        }
    };
    settings.enabled = true;
    if settings_loaded {
        let _ = save_settings(&settings);
    }

    diagnostics::init_logging(&settings.log_level);
    diagnostics::trace_startup("run: logging init done");
    #[cfg(feature = "local-llm")]
    crate::llm::engine::configure_llama_env_at_startup(&settings);
    let _ = text::skill::ensure_skills_dir();
    let _ = ensure_dictionary_file();

    let injector = create_injector();
    let cancel = CancellationToken::new();
    let http = HttpClient::new().expect("failed to create HTTP client");
    diagnostics::trace_startup("run: creating transcriber (may load local STT)");
    let transcriber_cancel = cancel.clone();
    let transcriber = create_transcriber(&settings, http.inner().clone(), transcriber_cancel.clone());
    diagnostics::trace_startup("run: transcriber ready");
    let controller = AppController::new(settings.clone(), injector.clone());
    diagnostics::trace_startup("run: creating AppContext");
    let context = Arc::new(AppContext::new(
        controller,
        transcriber,
        injector,
        http.inner().clone(),
        transcriber_cancel,
        &settings,
    ));
    diagnostics::trace_startup("run: AppContext ready, building Tauri app");

    #[cfg(all(desktop, not(any(debug_assertions, dev))))]
    let builder = tauri::Builder::default().plugin(tauri_plugin_single_instance::init(
        |app, argv, _cwd| {
            let urls = deeplink::veyro_urls_from_cli_args(argv);
            if urls.is_empty() {
                window::show_settings_window(app);
            } else {
                deeplink::handle_skill_import_urls(app, urls);
            }
        },
    ));
    #[cfg(not(all(desktop, not(any(debug_assertions, dev)))))]
    let builder = tauri::Builder::default();

    let specta_builder = ipc_specta::builder();

    let app = builder
        .plugin(tauri_plugin_deep_link::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_autostart::init(
            MacosLauncher::LaunchAgent,
            Some(vec!["--background"]),
        ))
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_process::init())
        .manage(context.clone())
        .invoke_handler(specta_builder.invoke_handler())
        .setup(move |app| {
            specta_builder.mount_events(app);
            let handle = app.handle().clone();

            diagnostics::trace_startup("setup: begin");
            crate::app::streaming_stt::spawn_streaming_event_loop(handle.clone(), context.clone());
            notify::init_platform();
            if let Err(error) = tray::setup_tray(&handle) {
                error!("tray setup failed: {error}");
                diagnostics::trace_startup(&format!("setup: tray failed: {error}"));
                #[cfg(any(debug_assertions, dev))]
                {
                    let _ = notify::notify(
                        &handle,
                        "Veyro",
                        &format!("Tray icon failed: {error}. Use the settings window."),
                    );
                }
            } else {
                tracing::info!("tray setup completed in app setup (before event loop Ready)");
                diagnostics::trace_startup("setup: tray ok");
            }
            diagnostics::trace_startup("setup: returning Ok (event loop will start)");

            Ok(())
        })
        .on_window_event(|window, event| {
            match event {
                tauri::WindowEvent::CloseRequested { api, .. } => {
                    if window.label() == window::TOOL_VOICE_FILES_WINDOW_LABEL
                        || window.label() == window::TOOL_DICTATION_TRANSCRIPTS_WINDOW_LABEL
                        || window.label() == window::TOOL_AUDIO_SRT_WINDOW_LABEL
                        || window.label() == window::TOOL_VOCAL_SEPARATOR_WINDOW_LABEL
                        || window.label() == window::TOOL_SPEECH_ANALYSIS_WINDOW_LABEL
                        || window.label() == window::TOOL_MCP_VOICE_CONSOLE_WINDOW_LABEL
                        || window.label() == window::TOOLS_WINDOW_LABEL
                    {
                        // Tool windows are ephemeral — allow the native close button to dismiss them.
                        return;
                    }

                    api.prevent_close();
                    if window.label() == window::SETTINGS_WINDOW_LABEL
                        || window.label() == window::ABOUT_WINDOW_LABEL
                    {
                        window::hide_settings_window(window);
                    } else if window.label() == window::SKILL_IMPORT_WINDOW_LABEL {
                        let app = window.app_handle();
                        deeplink::cancel_deeplink_skill_import(&app);
                    } else if window.label() == window::INIT_WINDOW_LABEL {
                        let _ = window.hide();
                    }
                }
                tauri::WindowEvent::Focused(focused) => {
                    if !focused {
                        window::maybe_release_webviews_if_minimized(window);
                    }
                }
                tauri::WindowEvent::Resized(_) => {
                    window::maybe_release_webviews_if_minimized(window);
                    if window.is_minimized().unwrap_or(false) {
                        return;
                    }
                    let app = window.app_handle();
                    if window.label() == window::SETTINGS_WINDOW_LABEL {
                        if let Some(webview) = app.get_webview_window(window::SETTINGS_WINDOW_LABEL) {
                            let ui_mode = app
                                .try_state::<Arc<AppContext>>()
                                .and_then(|ctx| {
                                    ctx.controller
                                        .lock()
                                        .ok()
                                        .map(|controller| controller.settings().ui_mode)
                                })
                                .unwrap_or(UiMode::Homemaker);
                            window::configure_window_for_ui_mode(&webview, ui_mode);
                        }
                    } else if window.label() == window::ABOUT_WINDOW_LABEL {
                        if let Some(webview) = app.get_webview_window(window::ABOUT_WINDOW_LABEL) {
                            window::configure_about_window(&webview);
                        }
                    }
                }
                _ => {}
            }
        })
        .build(tauri::generate_context!())
        .expect("error while building tauri application");
    diagnostics::trace_startup("run: tauri App built, starting event loop");
    app.run(|app, event| {
            match event {
                tauri::RunEvent::Ready => {
                    diagnostics::trace_startup("RunEvent::Ready");
                    bootstrap_application_after_ready(app);
                }
                tauri::RunEvent::ExitRequested { api, code, .. } => {
                    // Keep running in the tray after all WebViews are destroyed; allow Quit/updater restart.
                    if code.is_none() {
                        api.prevent_exit();
                    }
                }
                tauri::RunEvent::Exit => {
                    #[cfg(feature = "local-llm")]
                    crate::llm::engine::restore_llama_vulkan_backend_libraries();
                    game_input::unregister();
                    hotkey::capslock::restore_on_exit();
                    if let Some(ctx) = app.try_state::<Arc<AppContext>>() {
                        let manager = ctx.mcp_voice_console.manager.clone();
                        tauri::async_runtime::block_on(manager.disconnect_all());
                    }
                }
                _ => {}
            }
        });
}
