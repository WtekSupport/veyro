use std::sync::{
    atomic::{AtomicBool, AtomicU64, AtomicU32, Ordering},
    Arc, Mutex, RwLock,
};

use tauri::{AppHandle, Manager};
use tokio_util::sync::CancellationToken;
use tracing::warn;

use serde_json::Value;
use crate::app::activity_log::{ActivityLevel, ActivityLog};
use crate::app::controller::{AppController, SharedController};
use crate::app::dictation_session::DictationSession;
use crate::app::ptt_postprocess::PttPostprocessSession;
use crate::app::streaming_stt::StreamingDictationService;
use crate::app::state::AppState;
use crate::app::events::{emit_activity_log, emit_listening_stopped};
use crate::app::runtime::PipelineRuntime;
use crate::audio::monitor::MicMonitor;
use crate::audio::pipeline::AudioPipeline;
use crate::injection::focus_defer_buffer::FocusDeferBuffer;
use crate::injection::TextInjector;
use crate::app::controller::SettingsUpdatePlan;
use crate::app::model_idle::{dictation_activity_now_ms, note_dictation_activity};
use crate::app::memory::{collect_memory_snapshot, needs_local_stt, MemorySnapshot};
use crate::llm::LlmEngine;
use crate::llm::model_store::needs_local_llm;
use crate::settings::{has_api_key, AppSettings};
use crate::transcription::{create_transcriber, TranscriptionProvider};
use crate::speech_analysis_models::SpeechAnalysisModelSession;

pub struct AppContext {
    pub controller: SharedController,
    pub audio: Mutex<AudioPipeline>,
    pub runtime: Arc<PipelineRuntime>,
    root_cancel: CancellationToken,
    transcriber_cancel: Mutex<CancellationToken>,
    pub http: reqwest::Client,
    audio_callbacks_enabled: Arc<AtomicBool>,
    pub activity_log: Arc<ActivityLog>,
    /// Serializes PTT press/release so release cannot run before press finishes.
    pub ptt_lock: Mutex<()>,
    pub mic_level: Arc<AtomicU32>,
    pub mic_monitor: MicMonitor,
    pub llm_engine: Arc<RwLock<LlmEngine>>,
    pub llm_dictation_activity_ms: Arc<AtomicU64>,
    pub ptt_postprocess: PttPostprocessSession,
    pub dictation_session: Arc<DictationSession>,
    pub focus_defer_buffer: FocusDeferBuffer,
    pub speech_analysis_models: Arc<SpeechAnalysisModelSession>,
    pub mcp_voice_console: Arc<crate::tools::mcp_voice_console::McpVoiceConsoleState>,
    pub streaming_stt: StreamingDictationService,
}

impl AppContext {
    pub fn new(
        controller: AppController,
        transcriber: Arc<dyn TranscriptionProvider>,
        injector: Arc<dyn TextInjector>,
        http: reqwest::Client,
        transcriber_cancel: CancellationToken,
        settings: &AppSettings,
    ) -> Self {
        let root_cancel = CancellationToken::new();
        let activity_log = Arc::new(ActivityLog::new());
        let llm_engine = Arc::new(RwLock::new(LlmEngine::unloaded(None)));
        let llm_dictation_activity_ms =
            Arc::new(AtomicU64::new(dictation_activity_now_ms()));
        let dictation_session = Arc::new(DictationSession::new());
        let runtime = Arc::new(PipelineRuntime::new(
            transcriber,
            injector,
            http.clone(),
            root_cancel.clone(),
            activity_log.clone(),
            Arc::clone(&llm_engine),
            Arc::clone(&llm_dictation_activity_ms),
            Arc::clone(&dictation_session),
        ));
        let mic_monitor = MicMonitor::new();
        let mut audio = AudioPipeline::new(settings.vad_config());
        audio.set_mic_monitor(mic_monitor.clone());
        let mic_level = audio.mic_level_atomic();

        Self {
            controller: Arc::new(Mutex::new(controller)),
            audio: Mutex::new(audio),
            mic_level,
            mic_monitor,
            runtime,
            root_cancel,
            transcriber_cancel: Mutex::new(transcriber_cancel),
            http,
            audio_callbacks_enabled: Arc::new(AtomicBool::new(true)),
            activity_log,
            ptt_lock: Mutex::new(()),
            llm_engine: llm_engine.clone(),
            llm_dictation_activity_ms,
            ptt_postprocess: PttPostprocessSession::new(),
            dictation_session,
            focus_defer_buffer: FocusDeferBuffer::new(),
            speech_analysis_models: Arc::new(SpeechAnalysisModelSession::default()),
            mcp_voice_console: Arc::new({
                crate::diagnostics::trace_startup("AppContext: init mcp_voice_console");
                crate::tools::mcp_voice_console::McpVoiceConsoleState::new()
                    .expect("failed to init mcp voice console")
            }),
            streaming_stt: StreamingDictationService::new(),
        }
    }

    pub fn sync_streaming_audio_tap(&self) {
        let sink = self.streaming_stt.pcm_sink();
        if let Ok(audio) = self.audio.lock() {
            audio.set_streaming_pcm_sink(sink);
        }
    }

    pub fn recover_listening_if_continuous(&self, app: &AppHandle) {
        let Ok(mut controller) = self.controller.try_lock() else {
            return;
        };
        let _ = controller.recover_stale_listening(app);
    }

    /// Unstick capture UI / toggle latch / streaming worker so the hotkey can open a new take.
    pub fn recover_stale_capture_gate(&self, app: &AppHandle) {
        let toggle = crate::game_input::toggle_capture_state();
        let (ptt_flag_active, pipeline_busy, app_state) = self
            .controller
            .try_lock()
            .map(|c| {
                (
                    c.is_push_to_talk_active(),
                    c.is_ptt_pipeline_busy(),
                    c.status().state,
                )
            })
            .unwrap_or((false, false, AppState::Ready));

        let stream_live = self.audio.lock().ok().is_some_and(|audio| {
            audio.is_input_stream_active() || audio.is_capturing()
        });

        let orphan_toggle = matches!(
            toggle,
            crate::game_input::ToggleCapture::Starting
                | crate::game_input::ToggleCapture::Active
                | crate::game_input::ToggleCapture::Stopping
        ) && !ptt_flag_active
            && !pipeline_busy;
        let dead_take = toggle == crate::game_input::ToggleCapture::Active
            && ptt_flag_active
            && !stream_live
            && !pipeline_busy;

        let pending_segments = self.runtime.pending_count();
        let stuck_stopping = toggle == crate::game_input::ToggleCapture::Stopping
            && !ptt_flag_active
            && pending_segments == 0;
        if stuck_stopping {
            warn!(
                "recover_stale_capture_gate: clearing stuck Stopping (state={app_state:?})"
            );
            crate::game_input::reset_toggle_capture();
            if matches!(
                app_state,
                AppState::Transcribing | AppState::Processing | AppState::Injecting
            ) {
                if let Ok(mut controller) = self.controller.try_lock() {
                    let _ = controller.recover_to_ready(app);
                }
            }
        }

        if orphan_toggle {
            crate::game_input::reset_toggle_capture();
        }
        if dead_take {
            if let Ok(mut controller) = self.controller.try_lock() {
                controller.reset_ptt_active();
            }
            if let Ok(mut audio) = self.audio.lock() {
                let _ = audio.begin_ptt_release();
                audio.set_ptt_vad_segments_on_silence(false);
            }
        }
        if (orphan_toggle || dead_take) && self.streaming_stt.is_active() {
            if let Some(state) = app.try_state::<Arc<AppContext>>() {
                self.streaming_stt.stop_after_drain(app, &state);
            } else {
                self.streaming_stt.stop();
            }
            self.sync_streaming_audio_tap();
        } else if !ptt_flag_active
            && !crate::game_input::toggle_capture_active()
            && self.streaming_stt.is_active()
        {
            if let Some(state) = app.try_state::<Arc<AppContext>>() {
                self.streaming_stt.stop_after_drain(app, &state);
            } else {
                self.streaming_stt.stop();
            }
            self.sync_streaming_audio_tap();
        }

        if app_state == AppState::Listening && !pipeline_busy {
            if let Ok(mut controller) = self.controller.try_lock() {
                let _ = controller.recover_stale_listening(app);
                if controller.status().state == AppState::Listening {
                    emit_listening_stopped(app);
                    let _ = controller.recover_to_ready(app);
                }
            }
        }
    }

    /// Hard reset when the UI is stuck in Listening with no live capture (hotkey escape hatch).
    pub fn force_cancel_listening(&self, app: &AppHandle) {
        self.recover_stale_capture_gate(app);
        crate::game_input::overlay::router::on_listening_stopped(app);
    }

    fn defer_injection_without_abort(&self) -> bool {
        self.controller
            .try_lock()
            .ok()
            .is_some_and(|c| !c.settings().abort_on_focus_loss)
    }

    /// Keep injecting into the field captured at session start while work is still in flight
    /// (recording, pipeline, deferred buffer, or phase-1 text awaiting AI), even if focus moved.
    fn should_retain_stale_injection_target(&self) -> bool {
        if self.focus_defer_buffer.has_pending() {
            return true;
        }
        if self.runtime.pending_count() > 0 {
            return true;
        }
        if self.ptt_postprocess.has_injected_text() {
            return true;
        }
        self.controller
            .try_lock()
            .ok()
            .is_some_and(|c| c.status().state == AppState::Listening)
    }

    /// Abort-off + existing sticky field: keep the same dictation session across VAD Ready
    /// gaps while focus is away (preserves whisper prompt context, injection_count, buffer).
    fn should_continue_session_across_focus_loss(&self) -> bool {
        crate::injection::focus_defer_buffer::should_continue_session_across_focus_loss_state(
            !self.defer_injection_without_abort(),
            self.dictation_session.current_id(),
            crate::injection::focus_target::injection_target_hwnd(),
            crate::injection::focus_target::focus_target_matches(),
            self.focus_defer_buffer.has_pending(),
            self.runtime.pending_count(),
        )
    }

    fn capture_injection_target_and_sync_buffer(&self) {
        let prev_target = crate::injection::focus_target::injection_target_hwnd();
        #[cfg(windows)]
        {
            let abort_on_loss = self
                .controller
                .try_lock()
                .ok()
                .is_some_and(|c| c.settings().abort_on_focus_loss);
            let focus_matches = crate::injection::focus_target::focus_target_matches();
            // Sticky HWND is only for in-flight work (listening / pending / defer).
            // After idle Ready, always re-capture so a newly focused field wins.
            if crate::injection::focus_target::should_keep_sticky_injection_target(
                abort_on_loss,
                prev_target,
                focus_matches,
            ) && self.should_retain_stale_injection_target()
            {
                return;
            }
        }
        crate::injection::focus_target::capture_injection_target();
        let next_target = crate::injection::focus_target::injection_target_hwnd();
        if prev_target != 0 && next_target != 0 && prev_target != next_target {
            let abort_on_loss = self
                .controller
                .try_lock()
                .ok()
                .is_some_and(|c| c.settings().abort_on_focus_loss);
            let session_in_flight = self.should_retain_stale_injection_target();
            if crate::injection::focus_defer_buffer::should_clear_buffer_on_retarget(
                abort_on_loss,
                session_in_flight,
            ) {
                self.focus_defer_buffer.clear();
            }
        }
    }

    /// Starts a new dictation session (PTT press or idle→listening VAD).
    pub fn begin_dictation_session(&self, app: &AppHandle) -> u64 {
        let session_id = self.dictation_session.begin_session();
        // New session must not inherit a previous field HWND/focus.
        crate::injection::focus_target::clear_injection_target();
        self.capture_injection_target_and_sync_buffer();
        self.maybe_start_focus_watch(app, session_id);
        crate::tools::dictation_transcripts::ensure_active(Some(app), session_id);
        session_id
    }

    pub fn maybe_start_focus_watch(&self, app: &AppHandle, session_id: u64) {
        let abort_on_loss = self
            .controller
            .try_lock()
            .ok()
            .is_some_and(|c| c.settings().abort_on_focus_loss);
        let app_abort = app.clone();
        if abort_on_loss {
            crate::injection::focus_watch::start_focus_watch_abort(session_id, Box::new(move || {
                let Some(ctx) = app_abort.try_state::<Arc<AppContext>>() else {
                    return;
                };
                ctx.inner().abort_dictation_on_focus_loss(&app_abort);
            }));
            return;
        }

        let app_lost = app.clone();
        let app_regained = app.clone();
        crate::injection::focus_watch::start_focus_watch_defer(
            Box::new(move || {
                let Some(ctx) = app_lost.try_state::<Arc<AppContext>>() else {
                    return;
                };
                ctx.inner().on_focus_lost_defer(&app_lost);
            }),
            Box::new(move || {
                let Some(ctx) = app_regained.try_state::<Arc<AppContext>>() else {
                    return;
                };
                ctx.inner().schedule_flush_defer_buffer(&app_regained);
            }),
        );
    }

    pub fn should_defer_injection(&self) -> bool {
        let abort_on_loss = self
            .controller
            .try_lock()
            .ok()
            .is_some_and(|c| c.settings().abort_on_focus_loss);
        crate::injection::focus_target::should_defer_for_focus(abort_on_loss)
    }

    pub fn on_focus_lost_defer(&self, app: &AppHandle) {
        // Abort-off: only log. Keep target + focus watch so later segments buffer and flush on regain.
        self.record_activity(
            Some(app),
            ActivityLevel::Info,
            "activity.dictation.defer_focus_loss",
            serde_json::json!({
                "focus_hwnd": crate::injection::focus_target::injection_focus_hwnd(),
            }),
        );
    }

    pub fn schedule_flush_defer_buffer(&self, app: &AppHandle) {
        let app = app.clone();
        let ctx = app
            .try_state::<Arc<AppContext>>()
            .map(|state| state.inner().clone());
        let Some(ctx) = ctx else {
            return;
        };
        tauri::async_runtime::spawn(async move {
            crate::app::runtime::flush_focus_defer_buffer(&app, &ctx, true).await;
        });
    }

    pub fn append_deferred_injection(
        &self,
        app: &AppHandle,
        normalized: String,
        press_enter: bool,
        defer_ai: bool,
    ) {
        self.focus_defer_buffer
            .push_prepared(normalized.clone(), press_enter);
        if defer_ai {
            self.ptt_postprocess
                .record_phase1_injection(&normalized, press_enter);
        }
        let session_id = self.dictation_session.current_id();
        crate::tools::dictation_transcripts::append_text(Some(app), session_id, &normalized);
    }

    /// Whether the dictation-buffers UI should still show a live ("Сейчас") row.
    /// AI rewrite after inject must not keep a session marked active.
    fn dictation_transcript_still_live(&self) -> bool {
        if self.focus_defer_buffer.has_pending() {
            return true;
        }
        if self.runtime.pending_count() > 0 {
            return true;
        }
        self.controller
            .try_lock()
            .ok()
            .is_some_and(|c| c.status().state == AppState::Listening)
    }

    /// Close stale "active" transcript rows when dictation is idle (or keep only the live id).
    pub fn reconcile_dictation_transcripts(&self, app: &AppHandle) {
        if self.dictation_transcript_still_live() {
            crate::tools::dictation_transcripts::mark_done_except(
                Some(app),
                self.dictation_session.current_id(),
            );
        } else {
            crate::tools::dictation_transcripts::mark_all_active_done(Some(app));
        }
    }

    pub fn maybe_stop_focus_watch(&self, app: &AppHandle) {
        if !self.should_retain_stale_injection_target() {
            // Idle: always drop sticky field binding. Keeping it after Ready (even while
            // focus already moved) made the next utterance restore/defer into the old field.
            crate::injection::focus_watch::stop_focus_watch();
            crate::injection::focus_target::clear_injection_target();
        }
        self.reconcile_dictation_transcripts(app);
    }

    pub fn abort_dictation_on_focus_loss(&self, app: &AppHandle) {
        let enabled = self
            .controller
            .try_lock()
            .ok()
            .is_some_and(|c| c.settings().abort_on_focus_loss);
        if !enabled {
            return;
        }
        let Some(aborted_id) = self.dictation_session.abort_current() else {
            return;
        };

        self.cancel_pending(Some(app));

        if let Ok(mut audio) = self.audio.lock() {
            audio.drain_pending_segments();
            let _ = audio.begin_ptt_release();
        }

        if let Ok(mut controller) = self.controller.try_lock() {
            if controller.is_push_to_talk_active() {
                controller.reset_ptt_active();
            }
            let _ = controller.abort_processing(app);
        }

        crate::game_input::overlay::router::on_listening_stopped(app);
        self.reset_ptt_capture_session(Some(app));

        self.record_activity(
            Some(app),
            ActivityLevel::Warn,
            "activity.dictation.aborted_focus_loss",
            serde_json::json!({
                "session_id": aborted_id,
                "focus_hwnd": crate::injection::focus_target::injection_focus_hwnd(),
            }),
        );

        crate::injection::focus_watch::stop_focus_watch();
        crate::injection::focus_target::clear_injection_target();
        crate::tray::menu::refresh_tray_menu(app);
    }

    pub async fn unload_transcriber(&self) {
        self.runtime.unload_transcriber().await;
    }

    fn transcriber_cancel_token(&self) -> CancellationToken {
        self.transcriber_cancel
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// Cancel in-flight STT work and issue a fresh token for the next transcriber instance.
    pub(crate) fn rotate_transcriber_cancel(&self) -> CancellationToken {
        let mut guard = self
            .transcriber_cancel
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.cancel();
        *guard = CancellationToken::new();
        guard.clone()
    }

    pub async fn reload_transcriber(&self, settings: &AppSettings) {
        let transcriber = create_transcriber(
            settings,
            self.http.clone(),
            self.transcriber_cancel_token(),
        );
        self.runtime.replace_transcriber(transcriber).await;
    }

    pub fn unload_silero_te_engine(&self) {
        if let Ok(engine) = crate::text::silero_te::SileroTeEngine::global().lock() {
            engine.unload();
        }
    }

    pub fn sync_llm_engine(&self, settings: &AppSettings) {
        Self::sync_llm_engine_owned(settings, &self.llm_engine, &self.runtime, false);
    }

    fn sync_llm_engine_owned(
        settings: &AppSettings,
        llm_engine: &Arc<RwLock<LlmEngine>>,
        runtime: &Arc<PipelineRuntime>,
        defer_load: bool,
    ) {
        if needs_local_llm(settings) {
            let previous = llm_engine.write().ok().map(|mut guard| {
                std::mem::replace(
                    &mut *guard,
                    LlmEngine::unloaded(Some("reloading local LLM".to_string())),
                )
            });
            if let Some(previous) = previous {
                if previous.is_ready() {
                    previous.unload();
                }
            }

            let engine = if defer_load {
                LlmEngine::unloaded(Some(
                    "local LLM unloaded; will load on first rewrite".to_string(),
                ))
            } else {
                LlmEngine::from_settings(settings)
            };
            if let Ok(mut guard) = llm_engine.write() {
                *guard = engine.clone();
            }
            runtime.set_llm_engine(engine);
            return;
        }

        let previous = llm_engine.write().ok().map(|mut guard| {
            std::mem::replace(
                &mut *guard,
                LlmEngine::unloaded(Some(
                    "local LLM is not required for current settings".to_string(),
                )),
            )
        });
        if let Some(previous) = previous {
            if previous.is_ready() {
                previous.unload();
            }
        }
        let unloaded = llm_engine
            .read()
            .map(|guard| guard.clone())
            .unwrap_or_else(|poisoned| poisoned.into_inner().clone());
        runtime.set_llm_engine(unloaded);
    }

    pub fn ensure_local_llm(&self, settings: &AppSettings) -> Result<(), String> {
        LlmEngine::ensure_loaded(settings, &self.llm_engine)?;
        let engine = self
            .llm_engine
            .read()
            .map_err(|_| "local LLM engine lock poisoned".to_string())?
            .clone();
        self.runtime.set_llm_engine(engine);
        Ok(())
    }

    pub async fn apply_memory_policy(
        &self,
        app: Option<&AppHandle>,
        settings: &AppSettings,
        plan: &SettingsUpdatePlan,
    ) {
        let llm_was_ready = self.llm_engine.read().map(|e| e.is_ready()).unwrap_or(false);
        let whisper_was_loaded = self.runtime.is_whisper_model_loaded();

        if plan.purge_inference_memory {
            self.unload_silero_te_engine();
            self.record_activity(
                app,
                ActivityLevel::Info,
                "activity.memory.inference_purged",
                Value::Object(Default::default()),
            );
        }

        if plan.reload_transcriber {
            let _ = self.rotate_transcriber_cancel();
            self.reload_transcriber(settings).await;
        } else if !needs_local_stt(settings) && whisper_was_loaded {
            let _ = self.rotate_transcriber_cancel();
            self.reload_transcriber(settings).await;
        }

        if plan.reload_llm_engine || !needs_local_llm(settings) {
            let settings = settings.clone();
            let llm_engine = Arc::clone(&self.llm_engine);
            let runtime = Arc::clone(&self.runtime);
            let defer_llm_load = plan.reload_llm_engine;
            if tokio::task::spawn_blocking(move || {
                AppContext::sync_llm_engine_owned(
                    &settings,
                    &llm_engine,
                    &runtime,
                    defer_llm_load,
                );
            })
            .await
            .is_err()
            {
                tracing::warn!("local LLM reload task failed to run on blocking pool");
            }
        }

        if llm_was_ready && !needs_local_llm(settings) {
            self.record_activity(
                app,
                ActivityLevel::Info,
                "activity.memory.llm_unloaded",
                Value::Object(Default::default()),
            );
        }
        if whisper_was_loaded && !needs_local_stt(settings) {
            self.record_activity(
                app,
                ActivityLevel::Info,
                "activity.memory.whisper_unloaded",
                Value::Object(Default::default()),
            );
        }

        let _snapshot = app.map(|handle| collect_memory_snapshot(handle, self));
        let _ = _snapshot.unwrap_or(MemorySnapshot {
            whisper_loaded: self.runtime.is_whisper_model_loaded(),
            llm_loaded: self.llm_engine.read().map(|e| e.is_ready()).unwrap_or(false),
            settings_webview_alive: false,
            about_webview_alive: false,
        });
    }

    pub fn audio_callbacks_enabled(&self) -> bool {
        self.audio_callbacks_enabled.load(Ordering::SeqCst)
    }

    pub fn set_audio_callbacks_enabled(&self, enabled: bool) {
        self.audio_callbacks_enabled
            .store(enabled, Ordering::SeqCst);
    }

    /// Temporarily disables VAD/segment callbacks; re-enables on drop (including on panic/`?`).
    pub(crate) fn pause_audio_callbacks(&self) -> AudioCallbacksRestore<'_> {
        self.set_audio_callbacks_enabled(false);
        AudioCallbacksRestore { ctx: self }
    }

    pub fn reset_ptt_capture_session(&self, app: Option<&AppHandle>) {
        if let Ok(mut controller) = self.controller.try_lock() {
            controller.reset_ptt_active();
        }
        crate::game_input::reset_ptt_hardware_latch();
        if let Some(app) = app {
            if let Ok(mut controller) = self.controller.try_lock() {
                if controller.status().state == AppState::Listening
                    && !controller.is_ptt_pipeline_busy()
                {
                    emit_listening_stopped(app);
                    let _ = controller.recover_to_ready(app);
                }
            }
            crate::game_input::overlay::router::on_listening_stopped(app);
        }
    }

    pub fn record_activity(
        &self,
        app: Option<&AppHandle>,
        level: ActivityLevel,
        message_key: &str,
        message_args: Value,
    ) {
        note_dictation_activity(&self.llm_dictation_activity_ms, message_key);
        self.activity_log.push(level, message_key, message_args);

        if let Some(app) = app {
            emit_activity_log(app, &self.activity_log.snapshot());
        }
    }

    pub fn wire_audio_callbacks(self: &Arc<Self>, app: &tauri::AppHandle) {
        if let Ok(controller) = self.controller.lock() {
            let settings = controller.settings().clone();
            self.runtime.replay_spilled_segments(
                app.clone(),
                Arc::clone(&self.controller),
                settings,
            );
        }

        let ctx = Arc::clone(self);
        let app_handle = app.clone();
        let callbacks_enabled = Arc::clone(&self.audio_callbacks_enabled);

        let on_speech_started = Arc::new(move || {
            if !callbacks_enabled.load(Ordering::SeqCst) {
                ctx.record_activity(
                    Some(&app_handle),
                    ActivityLevel::Warn,
                    "activity.speech_ignored_lock",
                    Value::Object(Default::default()),
                );
                return;
            }

            let Ok(mut controller) = ctx.controller.try_lock() else {
                ctx.record_activity(
                    Some(&app_handle),
                    ActivityLevel::Warn,
                    "activity.speech_controller_busy",
                    Value::Object(Default::default()),
                );
                return;
            };

            ctx.record_activity(
                Some(&app_handle),
                ActivityLevel::Info,
                "activity.vad.speech_started",
                Value::Object(Default::default()),
            );

            let settings = controller.settings().clone();
            let backlogged = ctx.runtime.pending_count() > 0;
            if !settings.push_to_talk
                && (!backlogged || !settings.should_reduce_prewarm_when_backlogged())
            {
                ctx.spawn_local_stt_load_in_background(&settings);
            }
            let ptt_streaming = settings.push_to_talk
                && controller.is_push_to_talk_active()
                && settings.ptt_hold;
            let stream_live = !controller.status().ptt_hold;
            let was_ready = controller.status().state == crate::app::state::AppState::Ready;
            let _ = controller.on_speech_started(&app_handle);
            let session_id = ctx.dictation_session.current_id();
            drop(controller);

            if !settings.push_to_talk && crate::settings::should_use_streaming_stt(&settings) {
                ctx.streaming_stt.try_start(&settings, session_id);
                ctx.sync_streaming_audio_tap();
            }

            if was_ready && settings.recording_indicator && !settings.push_to_talk {
                crate::game_input::overlay::router::show_recording_overlay(&app_handle);
            }

            if stream_live || ptt_streaming {
                let pending = ctx.runtime.pending_count();
                if was_ready && pending == 0 && !ptt_streaming {
                    if ctx.should_continue_session_across_focus_loss() {
                        // Do not begin_session(): that would wipe STT/prompt context and
                        // injection_count while the user is still away from the field.
                        let session_id = ctx.dictation_session.current_id();
                        ctx.capture_injection_target_and_sync_buffer();
                        ctx.maybe_start_focus_watch(&app_handle, session_id);
                        crate::tools::dictation_transcripts::ensure_active(
                            Some(&app_handle),
                            session_id,
                        );
                    } else {
                        ctx.begin_dictation_session(&app_handle);
                    }
                } else {
                    ctx.capture_injection_target_and_sync_buffer();
                    let session_id = ctx.dictation_session.current_id();
                    if session_id == 0 {
                        ctx.begin_dictation_session(&app_handle);
                    } else {
                        ctx.maybe_start_focus_watch(&app_handle, session_id);
                    }
                }
            }
        });

        let ctx = Arc::clone(self);
        let app_handle = app.clone();
        let callbacks_enabled = Arc::clone(&self.audio_callbacks_enabled);

        let on_speech_ended = Arc::new(move |segment: crate::audio::segment::AudioSegment| {
            if !callbacks_enabled.load(Ordering::SeqCst) {
                ctx.record_activity(
                    Some(&app_handle),
                    ActivityLevel::Warn,
                    "activity.segment_dropped_lock",
                    serde_json::json!({ "ms": segment.duration_ms }),
                );
                return;
            }

            if segment.is_empty() {
                ctx.record_activity(
                    Some(&app_handle),
                    ActivityLevel::Warn,
                    "activity.segment_dropped_empty",
                    Value::Object(Default::default()),
                );
                return;
            }

            let settings = ctx
                .controller
                .try_lock()
                .ok()
                .map(|controller| controller.settings().clone());

            let Some(settings) = settings else {
                ctx.record_activity(
                    Some(&app_handle),
                    ActivityLevel::Warn,
                    "activity.segment_dropped_busy",
                    Value::Object(Default::default()),
                );
                return;
            };

            if settings.requires_api_key_for_transcription() && !has_api_key() {
                ctx.record_activity(
                    Some(&app_handle),
                    ActivityLevel::Error,
                    "activity.segment_no_api_key",
                    serde_json::json!({ "ms": segment.duration_ms }),
                );
                return;
            }

            if ctx.streaming_stt.is_active() {
                let app_bg = app_handle.clone();
                let ctx_bg = Arc::clone(&ctx);
                let segment_bg = segment.clone();
                let settings_bg = settings.clone();
                std::thread::Builder::new()
                    .name("streaming-segment-end".into())
                    .spawn(move || {
                        let produced =
                            ctx_bg.streaming_stt.end_utterance_and_drain(&app_bg, &ctx_bg, 800);
                        if produced {
                            ctx_bg.recover_listening_if_continuous(&app_bg);
                            ctx_bg.record_activity(
                                Some(&app_bg),
                                ActivityLevel::Info,
                                "activity.vad.segment_ended",
                                serde_json::json!({
                                    "ms": segment_bg.duration_ms,
                                    "streaming": true,
                                }),
                            );
                            return;
                        }
                        if let Some(state) = app_bg.try_state::<Arc<AppContext>>() {
                            ctx_bg.streaming_stt.stop_after_drain(&app_bg, &state);
                        } else {
                            ctx_bg.streaming_stt.stop();
                        }
                        ctx_bg.sync_streaming_audio_tap();
                        ctx_bg.recover_listening_if_continuous(&app_bg);
                        let segment_ms = segment_bg.duration_ms;
                        match ctx_bg.runtime.enqueue_segment(
                            app_bg.clone(),
                            ctx_bg.controller.clone(),
                            segment_bg,
                            settings_bg,
                        ) {
                            crate::app::runtime::EnqueueResult::Ok { .. } => {
                                ctx_bg.record_activity(
                                    Some(&app_bg),
                                    ActivityLevel::Info,
                                    "activity.vad.segment_ended",
                                    serde_json::json!({
                                        "ms": segment_ms,
                                        "streaming_fallback": true,
                                    }),
                                );
                            }
                            other => {
                                ctx_bg.record_activity(
                                    Some(&app_bg),
                                    ActivityLevel::Warn,
                                    "activity.segment_dropped_queue_full",
                                    serde_json::json!({ "detail": format!("{other:?}") }),
                                );
                            }
                        }
                    })
                    .ok();
                return;
            }

            match ctx.runtime.enqueue_segment(
                app_handle.clone(),
                ctx.controller.clone(),
                segment.clone(),
                settings,
            ) {
                crate::app::runtime::EnqueueResult::Ok { .. } => {
                    ctx.record_activity(
                        Some(&app_handle),
                        ActivityLevel::Info,
                        "activity.vad.segment_ended",
                        serde_json::json!({ "ms": segment.duration_ms }),
                    );
                }
                crate::app::runtime::EnqueueResult::DiskQueueFull => {
                    ctx.record_activity(
                        Some(&app_handle),
                        ActivityLevel::Error,
                        "activity.segment_queue_disk_full",
                        serde_json::json!({ "ms": segment.duration_ms }),
                    );
                }
                crate::app::runtime::EnqueueResult::PendingQueueFull => {
                    ctx.record_activity(
                        Some(&app_handle),
                        ActivityLevel::Warn,
                        "activity.segment_dropped_queue_full",
                        serde_json::json!({ "ms": segment.duration_ms }),
                    );
                }
                crate::app::runtime::EnqueueResult::QueueClosed => {
                    ctx.record_activity(
                        Some(&app_handle),
                        ActivityLevel::Warn,
                        "activity.segment_dropped_busy",
                        Value::Object(Default::default()),
                    );
                }
            }
        });

        match self.audio.lock() {
            Ok(mut audio) => {
                audio.set_callbacks(on_speech_started, on_speech_ended);
            }
            Err(_) => {
                self.record_activity(
                    Some(app),
                    ActivityLevel::Error,
                    "activity.audio.callback_wire_failed",
                    Value::Object(Default::default()),
                );
            }
        }

        self.record_activity(
            Some(app),
            ActivityLevel::Info,
            "activity.ready",
            Value::Object(Default::default()),
        );
    }

    pub fn cancel_pending(&self, app: Option<&AppHandle>) {
        self.runtime.cancel_pending();
        if let Ok(controller) = self.controller.try_lock() {
            self.runtime.clear_spill_queue(controller.settings());
        }
        self.root_cancel.cancel();
        self.ptt_postprocess.reset();
        self.focus_defer_buffer.clear();
        if let Ok(audio) = self.audio.lock() {
            audio.set_ptt_vad_segments_on_silence(false);
        }
        crate::injection::focus_watch::stop_focus_watch();
        crate::injection::focus_target::clear_injection_target();
        crate::tools::dictation_transcripts::mark_all_active_done(app);
    }
}

pub(crate) struct AudioCallbacksRestore<'a> {
    ctx: &'a AppContext,
}

impl Drop for AudioCallbacksRestore<'_> {
    fn drop(&mut self) {
        self.ctx.set_audio_callbacks_enabled(true);
    }
}
