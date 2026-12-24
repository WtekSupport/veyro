use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crossbeam_channel::{bounded, Receiver, Sender};
use tauri::{AppHandle, Manager};
use tracing::warn;

use crate::app::context::AppContext;
use crate::app::events::{emit_stt_hypothesis, StreamingHypothesisKind};
use crate::app::streaming_inject::StreamingInjectSession;
use crate::injection::live;
use crate::settings::{should_use_streaming_stt, AppSettings};
use crate::tools::heavy_job::STAGE_STACK;
use crate::transcription::streaming::{
    streaming_backend_for_settings, StreamingSttBackend, StreamingSttStartOptions,
};
use crate::text::normalize::ensure_spaces_after_punctuation;
use crate::transcription::streaming::StreamingSttEvent;

enum WorkerCommand {
    UtteranceEnd,
    Stop,
}

pub enum WorkerToMain {
    Partial {
        session_id: u64,
        text: String,
        utterance_id: u32,
    },
    Final {
        session_id: u64,
        text: String,
        utterance_id: u32,
    },
    Error(String),
    Stopped,
}

pub struct StreamingDictationService {
    active: AtomicBool,
    pcm_tx: Mutex<Option<Sender<Vec<f32>>>>,
    cmd_tx: Mutex<Option<Sender<WorkerCommand>>>,
    worker: Mutex<Option<JoinHandle<()>>>,
    event_rx: Mutex<Option<Receiver<WorkerToMain>>>,
    pub inject: StreamingInjectSession,
}

impl Default for StreamingDictationService {
    fn default() -> Self {
        Self::new()
    }
}

impl StreamingDictationService {
    pub fn new() -> Self {
        Self {
            active: AtomicBool::new(false),
            pcm_tx: Mutex::new(None),
            cmd_tx: Mutex::new(None),
            worker: Mutex::new(None),
            event_rx: Mutex::new(None),
            inject: StreamingInjectSession::new(),
        }
    }

    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::SeqCst)
    }

    pub fn pcm_sink(&self) -> Option<Sender<Vec<f32>>> {
        self.pcm_tx.lock().ok().and_then(|g| g.clone())
    }

    pub fn try_start(&self, settings: &AppSettings, session_id: u64) {
        if !should_use_streaming_stt(settings) {
            return;
        }
        if self.active.load(Ordering::SeqCst) {
            return;
        }
        let silence_ms = settings.vad_config().silence_timeout_ms;
        if let Err(error) = self.start_inner(settings.clone(), session_id, silence_ms) {
            warn!("streaming STT start failed: {error}");
        }
    }

    fn start_inner(
        &self,
        settings: AppSettings,
        session_id: u64,
        silence_ms: u32,
    ) -> Result<(), String> {
        let _ = self.stop_inner();
        self.inject.reset();

        let (cmd_tx, cmd_rx) = bounded::<WorkerCommand>(32);
        let (pcm_tx, pcm_rx) = bounded::<Vec<f32>>(64);
        let (event_tx, event_rx) = bounded::<WorkerToMain>(256);

        *self.pcm_tx.lock().map_err(|_| "lock")? = Some(pcm_tx);
        *self.cmd_tx.lock().map_err(|_| "lock")? = Some(cmd_tx);
        *self.event_rx.lock().map_err(|_| "lock")? = Some(event_rx);

        let worker = thread::Builder::new()
            .name("streaming-stt".into())
            .stack_size(STAGE_STACK)
            .spawn(move || streaming_worker(cmd_rx, pcm_rx, event_tx, settings, session_id, silence_ms))
            .map_err(|e| e.to_string())?;
        *self.worker.lock().map_err(|_| "lock")? = Some(worker);
        self.active.store(true, Ordering::SeqCst);
        Ok(())
    }

    pub fn drain_events(&self, app: &AppHandle, ctx: &Arc<AppContext>) {
        let events: Vec<WorkerToMain> = self
            .event_rx
            .lock()
            .ok()
            .and_then(|guard| guard.as_ref().map(|rx| rx.try_iter().collect()))
            .unwrap_or_default();
        for event in events {
            apply_worker_event(app, ctx, self, event);
        }
    }

    pub fn on_utterance_end(&self) {
        if let Some(tx) = self.cmd_tx.lock().ok().and_then(|g| g.clone()) {
            let _ = tx.try_send(WorkerCommand::UtteranceEnd);
        }
    }

    pub fn produced_text(&self) -> bool {
        !self.inject.display_text().trim().is_empty()
    }

    /// Flush the streaming backend and drain inject/hypothesis events (call off the VAD thread).
    pub fn end_utterance_and_drain(
        &self,
        app: &AppHandle,
        ctx: &Arc<AppContext>,
        timeout_ms: u64,
    ) -> bool {
        self.on_utterance_end();
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        while Instant::now() < deadline {
            self.drain_events(app, ctx);
            if self.produced_text() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        self.drain_events(app, ctx);
        self.produced_text()
    }

    pub fn stop(&self) {
        let _ = self.stop_inner();
    }

    pub fn stop_after_drain(&self, app: &AppHandle, ctx: &Arc<AppContext>) {
        self.drain_events(app, ctx);
        let _ = self.stop_inner();
    }

    fn stop_inner(&self) -> Result<(), String> {
        if let Some(tx) = self.cmd_tx.lock().ok().and_then(|g| g.clone()) {
            let _ = tx.try_send(WorkerCommand::Stop);
        }
        if let Some(handle) = self.worker.lock().ok().and_then(|mut g| g.take()) {
            let _ = handle.join();
        }
        *self.pcm_tx.lock().map_err(|_| "lock")? = None;
        *self.cmd_tx.lock().map_err(|_| "lock")? = None;
        *self.event_rx.lock().map_err(|_| "lock")? = None;
        self.active.store(false, Ordering::SeqCst);
        Ok(())
    }
}

pub fn spawn_streaming_event_loop(app: AppHandle, ctx: Arc<AppContext>) {
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            if let Some(state) = app.try_state::<Arc<AppContext>>() {
                state.streaming_stt.drain_events(&app, &state);
            }
            let _ = ctx.clone();
        }
    });
}

fn streaming_worker(
    cmd_rx: Receiver<WorkerCommand>,
    pcm_rx: Receiver<Vec<f32>>,
    event_tx: Sender<WorkerToMain>,
    settings: AppSettings,
    session_id: u64,
    silence_ms: u32,
) {
    let backend: Option<Box<dyn StreamingSttBackend>> =
        match streaming_backend_for_settings(&settings) {
            Ok(mut b) => {
                let opts = StreamingSttStartOptions {
                    settings: settings.clone(),
                    final_silence_ms: silence_ms,
                };
                if let Err(error) = b.start(opts) {
                    let _ = event_tx.send(WorkerToMain::Error(error));
                    None
                } else {
                    Some(b)
                }
            }
            Err(error) => {
                let _ = event_tx.send(WorkerToMain::Error(error));
                None
            }
        };

    let Some(mut backend) = backend else {
        let _ = event_tx.send(WorkerToMain::Stopped);
        return;
    };

    loop {
        let mut stopped = false;
        while let Ok(cmd) = cmd_rx.try_recv() {
            match cmd {
                WorkerCommand::UtteranceEnd => {
                    let _ = backend.flush_utterance();
                    forward_backend_events(&mut backend, &event_tx, session_id);
                }
                WorkerCommand::Stop => {
                    stopped = true;
                    break;
                }
            }
        }
        if stopped {
            break;
        }

        while let Ok(samples) = pcm_rx.try_recv() {
            if let Err(error) = backend.push_pcm_f32(16_000, &samples) {
                let _ = event_tx.send(WorkerToMain::Error(error));
            } else {
                forward_backend_events(&mut backend, &event_tx, session_id);
            }
        }

        forward_backend_events(&mut backend, &event_tx, session_id);

        match cmd_rx.recv_timeout(std::time::Duration::from_millis(15)) {
            Ok(WorkerCommand::UtteranceEnd) => {
                let _ = backend.flush_utterance();
                forward_backend_events(&mut backend, &event_tx, session_id);
            }
            Ok(WorkerCommand::Stop) => break,
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
        }
    }

    let _ = backend.stop();
    let _ = event_tx.send(WorkerToMain::Stopped);
}

fn forward_backend_events(
    backend: &mut Box<dyn StreamingSttBackend>,
    event_tx: &Sender<WorkerToMain>,
    session_id: u64,
) {
    for event in backend.as_mut().poll_events() {
        match event {
            StreamingSttEvent::Partial { text, utterance_id } => {
                let _ = event_tx.send(WorkerToMain::Partial {
                    session_id,
                    text,
                    utterance_id,
                });
            }
            StreamingSttEvent::Final { text, utterance_id } => {
                let _ = event_tx.send(WorkerToMain::Final {
                    session_id,
                    text,
                    utterance_id,
                });
            }
            StreamingSttEvent::Error(message) => {
                let _ = event_tx.send(WorkerToMain::Error(message));
            }
        }
    }
}

fn apply_worker_event(
    app: &AppHandle,
    ctx: &Arc<AppContext>,
    service: &StreamingDictationService,
    event: WorkerToMain,
) {
    match event {
        WorkerToMain::Partial {
            session_id,
            text,
            utterance_id,
        } => {
            emit_stt_hypothesis(
                app,
                StreamingHypothesisKind::Partial,
                &text,
                utterance_id,
                session_id,
            );
            let Some((prev_chars, display)) = service.inject.on_partial(&text) else {
                return;
            };
            let soft = ctx
                .controller
                .try_lock()
                .map(|c| c.settings().soft_line_breaks)
                .unwrap_or(true);
            if ctx.should_defer_injection() {
                return;
            }
            if let Err(error) = live::replace_trailing_injected_text(prev_chars, &display, soft) {
                warn!("streaming partial inject failed: {error}");
            }
        }
        WorkerToMain::Final {
            session_id,
            text,
            utterance_id,
        } => {
            emit_stt_hypothesis(
                app,
                StreamingHypothesisKind::Final,
                &text,
                utterance_id,
                session_id,
            );
            let Some((prev_chars, display)) = service.inject.on_final(&text) else {
                return;
            };
            let settings = ctx
                .controller
                .try_lock()
                .map(|c| c.settings().clone())
                .unwrap_or_default();
            let soft = settings.soft_line_breaks;
            let piece = text.trim();
            let segment_text = if piece.is_empty() {
                String::new()
            } else {
                ensure_spaces_after_punctuation(&format!("{piece} "))
            };
            let defer_injection = ctx.should_defer_injection();
            if defer_injection {
                let defer_ai = settings.ai_postprocess_mode().is_some();
                ctx.append_deferred_injection(app, segment_text, false, defer_ai);
            } else if let Err(error) =
                live::replace_trailing_injected_text(prev_chars, &display, soft)
            {
                warn!("streaming final inject failed: {error}");
            }
            ctx.dictation_session
                .record_injection_with_ending(false);
            crate::tools::dictation_transcripts::append_text(
                Some(app),
                session_id,
                &format!("{text} "),
            );
            if settings.ai_postprocess_mode().is_some() && !defer_injection {
                ctx.ptt_postprocess
                    .record_phase1_injection(&display, false);
                ctx.ptt_postprocess
                    .set_injected_trailing_chars(service.inject.trailing_char_count());
            }
        }
        WorkerToMain::Error(message) => {
            warn!("streaming STT error: {message}");
            service.active.store(false, Ordering::SeqCst);
            ctx.record_activity(
                Some(app),
                crate::app::activity_log::ActivityLevel::Error,
                "activity.streaming.error",
                serde_json::json!({ "message": message }),
            );
        }
        WorkerToMain::Stopped => {
            service.active.store(false, Ordering::SeqCst);
        }
    }
}
