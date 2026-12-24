use std::sync::{Arc, Mutex};

#[cfg(feature = "local-llm")]
use std::num::NonZeroU32;
#[cfg(feature = "local-llm")]
use std::thread::JoinHandle;
#[cfg(feature = "local-llm")]
use tracing::{info, warn};

use crate::llm::model_store::{needs_local_llm, selected_model_exists};
#[cfg(feature = "local-llm")]
use crate::llm::load_profile::{load_profile, moe_cpu_layer_patterns, LocalLlmLoadProfile};
use crate::llm::user_error;
#[cfg(feature = "local-llm")]
use crate::tools::heavy_job::STAGE_STACK;
#[cfg(feature = "local-llm")]
use crate::llm::model_store::{model_path_for, resolve_model_path};
#[cfg(feature = "local-llm")]
use crate::settings::{local_llm_gpu_compiled, LlmModelKind, UiLocale};
use crate::settings::{AppSettings, TextRewriteProvider};

#[cfg(feature = "local-llm")]
static LLM_GENERATION_ABORT: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Request immediate cancellation of any in-flight local LLM generation loop.
pub fn request_generation_abort() {
    #[cfg(feature = "local-llm")]
    LLM_GENERATION_ABORT.store(true, std::sync::atomic::Ordering::SeqCst);
}

#[cfg(feature = "local-llm")]
fn clear_generation_abort() {
    LLM_GENERATION_ABORT.store(false, std::sync::atomic::Ordering::SeqCst);
}

#[cfg(feature = "local-llm")]
const GEC_N_CTX: u32 = 512;
const DEFAULT_MAX_TOKENS: u32 = 2048;
const GEC_MAX_TOKENS: u32 = 512;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct LlmCompletionParams {
    pub temperature: f32,
    pub max_tokens: u32,
    /// When true, pre-fill an empty reasoning block so Qwen3-style models skip thinking.
    pub disable_thinking: bool,
    /// Use the smaller GEC context window (512 tokens).
    pub use_gec_context: bool,
    /// MCP local agent: ephemeral 8k context (avoids prompt overflow with tool catalog).
    pub use_mcp_context: bool,
}

impl LlmCompletionParams {
    pub fn for_gec() -> Self {
        Self {
            temperature: 0.0,
            max_tokens: GEC_MAX_TOKENS,
            disable_thinking: false,
            use_gec_context: true,
            use_mcp_context: false,
        }
    }

    pub fn for_rewrite(temperature: f32, model: crate::settings::LlmModelKind) -> Self {
        Self {
            temperature,
            max_tokens: DEFAULT_MAX_TOKENS,
            disable_thinking: model.disable_thinking_for_text_rewrite(),
            use_gec_context: false,
            use_mcp_context: false,
        }
    }

    pub fn for_optimization_rewrite(temperature: f32) -> Self {
        Self {
            temperature,
            max_tokens: 512,
            disable_thinking: true,
            use_gec_context: false,
            use_mcp_context: false,
        }
    }

    pub fn for_prewarm() -> Self {
        Self {
            temperature: 0.0,
            max_tokens: 8,
            disable_thinking: true,
            use_gec_context: false,
            use_mcp_context: false,
        }
    }

    /// Short JSON steps for MCP local agent (fits in n_ctx next to tool catalog).
    pub fn for_mcp_agent_step(model: crate::settings::LlmModelKind) -> Self {
        Self {
            temperature: 0.2,
            max_tokens: 384,
            disable_thinking: model.disable_thinking_for_mcp_agent(),
            use_gec_context: false,
            use_mcp_context: true,
        }
    }

    #[cfg(feature = "local-llm")]
    pub fn context_n_ctx(&self, profile: &LocalLlmLoadProfile) -> u32 {
        if self.use_mcp_context {
            profile.mcp_n_ctx
        } else if self.use_gec_context {
            GEC_N_CTX
        } else {
            profile.rewrite_n_ctx
        }
    }
}

#[derive(Clone)]
pub struct LlmEngine {
    inner: Arc<Mutex<LlmEngineState>>,
}

impl Drop for LlmEngine {
    fn drop(&mut self) {
        if Arc::strong_count(&self.inner) == 1 && self.is_ready() {
            self.unload();
        }
    }
}

enum LlmEngineState {
    Unloaded {
        reason: Option<String>,
    },
    #[cfg(feature = "local-llm")]
    Ready {
        worker: LocalLlmWorker,
        model_path: std::path::PathBuf,
    },
}

#[cfg(feature = "local-llm")]
struct LocalLlmWorker {
    tx: crossbeam_channel::Sender<WorkerCommand>,
    join: Mutex<Option<JoinHandle<()>>>,
}

#[cfg(feature = "local-llm")]
pub(crate) enum WorkerCommand {
    Complete {
        system: String,
        user: String,
        params: LlmCompletionParams,
        reply: tokio::sync::oneshot::Sender<Result<String, String>>,
    },
    Shutdown {
        reply: std::sync::mpsc::SyncSender<()>,
    },
}

#[cfg(feature = "local-llm")]
#[derive(Debug, serde::Serialize, serde::Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub(crate) enum WorkerIpc {
    Load {
        model_path: String,
        profile: LocalLlmLoadProfile,
        use_gpu: bool,
    },
    Complete {
        system: String,
        user: String,
        params: LlmCompletionParams,
    },
    Shutdown,
    Ready,
    LoadError {
        message: String,
    },
    CompleteResult {
        text: Option<String>,
        error: Option<String>,
    },
    ShutdownAck,
}

#[cfg(feature = "local-llm")]
#[ouroboros::self_referencing]
struct RewriteSession {
    model: llama_cpp_2::model::LlamaModel,
    #[borrows(model)]
    #[not_covariant]
    context: llama_cpp_2::context::LlamaContext<'this>,
}

#[cfg(feature = "local-llm")]
pub(crate) struct LoadedLlmSession {
    rewrite: RewriteSession,
    profile: LocalLlmLoadProfile,
}

#[cfg(feature = "local-llm")]
static LLAMA_BACKEND: std::sync::OnceLock<llama_cpp_2::llama_backend::LlamaBackend> =
    std::sync::OnceLock::new();

#[cfg(feature = "local-llm")]
static LLAMA_VULKAN_DISABLED_AT_START: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Must run before the first [`LlamaBackend::init`] (ggml backend registry is process-global).
#[cfg(feature = "local-llm")]
pub fn prepare_llama_process_env_for_model(kind: LlmModelKind) {
    if !kind.requires_cpu_llama_load() {
        return;
    }
    std::env::set_var("GGML_DISABLE_VULKAN", "1");
    std::env::set_var("GGML_VK_DISABLE_HOST_VISIBLE_VIDMEM", "1");
    crate::llm::vulkan_backend::hide_vulkan_backend_libraries();
    LLAMA_VULKAN_DISABLED_AT_START.store(true, std::sync::atomic::Ordering::SeqCst);
}

#[cfg(feature = "local-llm")]
pub fn restore_llama_vulkan_backend_libraries() {
    if LLAMA_VULKAN_DISABLED_AT_START.load(std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    crate::llm::vulkan_backend::restore_vulkan_backend_libraries();
}

/// Before Tauri/ML init: quarantine Vulkan when gpt-oss needs a CPU-only llama path.
#[cfg(feature = "local-llm")]
pub fn early_llama_vulkan_mitigation() {
    let Ok(settings) = crate::settings::load_settings() else {
        return;
    };
    configure_llama_env_at_startup(&settings);
}

#[cfg(feature = "local-llm")]
pub fn configure_llama_env_at_startup(settings: &AppSettings) {
    if settings.local_llm_model.requires_cpu_llama_load() {
        prepare_llama_process_env_for_model(settings.local_llm_model);
    } else {
        crate::llm::vulkan_backend::restore_vulkan_backend_libraries();
    }
}

#[cfg(feature = "local-llm")]
pub fn ensure_llama_cpu_only_env(kind: LlmModelKind, locale: UiLocale) -> Result<(), String> {
    if !kind.requires_cpu_llama_load() {
        return Ok(());
    }
    if LLAMA_BACKEND.get().is_some()
        && !LLAMA_VULKAN_DISABLED_AT_START.load(std::sync::atomic::Ordering::SeqCst)
    {
        return Err(user_error::llama_vulkan_already_initialized_message(locale));
    }
    prepare_llama_process_env_for_model(kind);
    if crate::llm::vulkan_backend::active_vulkan_backend_libraries_present() {
        return Err(user_error::llama_vulkan_dll_still_present_message(locale));
    }
    Ok(())
}

#[cfg(feature = "local-llm")]
fn llama_use_gpu(settings: &AppSettings) -> bool {
    settings.local_llm_use_gpu
        && local_llm_gpu_compiled()
        && !settings.local_llm_model.requires_cpu_llama_load()
}

#[cfg(feature = "local-llm")]
fn shared_llama_backend() -> Result<&'static llama_cpp_2::llama_backend::LlamaBackend, String> {
    use llama_cpp_2::llama_backend::LlamaBackend;
    use llama_cpp_2::LlamaCppError;

    if let Some(backend) = LLAMA_BACKEND.get() {
        return Ok(backend);
    }

    if LLAMA_VULKAN_DISABLED_AT_START.load(std::sync::atomic::Ordering::SeqCst) {
        std::env::set_var("GGML_DISABLE_VULKAN", "1");
        std::env::set_var("GGML_VK_DISABLE_HOST_VISIBLE_VIDMEM", "1");
        crate::llm::vulkan_backend::hide_vulkan_backend_libraries();
    }

    match LlamaBackend::init() {
        Ok(backend) => {
            let _ = LLAMA_BACKEND.set(backend);
            Ok(LLAMA_BACKEND.get().expect("llama backend initialized"))
        }
        Err(LlamaCppError::BackendAlreadyInitialized) => LLAMA_BACKEND.get().ok_or_else(|| {
            "llama backend marked initialized but singleton missing".to_string()
        }),
        Err(error) => Err(format!("llama backend init failed: {error}")),
    }
}

impl LlmEngine {
    pub fn unloaded(reason: Option<String>) -> Self {
        Self {
            inner: Arc::new(Mutex::new(LlmEngineState::Unloaded { reason })),
        }
    }

    pub fn from_settings(settings: &AppSettings) -> Self {
        if !needs_local_llm(settings) {
            return Self::unloaded(Some(
                "local LLM is not required for current settings".to_string(),
            ));
        }
        Self::from_settings_for_local_model(settings)
    }

    /// Load the selected local model when text rewrite provider is Local (e.g. speech-analysis coach).
    pub fn ensure_loaded_for_text_rewrite(
        settings: &AppSettings,
        engine: &Arc<std::sync::RwLock<LlmEngine>>,
    ) -> Result<(), String> {
        if !matches!(settings.text_rewrite_provider, TextRewriteProvider::Local) {
            return Ok(());
        }
        Self::ensure_local_model_into_engine(settings, engine)
            .map_err(|technical| user_error::localize_llm_error(&technical, settings))
    }

    /// Load `settings.local_llm_model` for MCP agent runs (not tied to text rewrite provider).
    pub fn ensure_loaded_for_mcp_agent(
        settings: &AppSettings,
        engine: &Arc<std::sync::RwLock<LlmEngine>>,
    ) -> Result<(), String> {
        #[cfg(not(feature = "local-llm"))]
        {
            let _ = (settings, engine);
            return Err("tools.mcpVoiceConsole.llmNotAvailable".to_string());
        }
        #[cfg(feature = "local-llm")]
        {
            if let Err(message) =
                ensure_llama_cpu_only_env(settings.local_llm_model, settings.ui_locale)
            {
                return Err(message);
            }
            Self::ensure_local_model_into_engine(settings, engine)
                .map_err(|technical| user_error::mcp_llm_user_message(&technical, settings))
        }
    }

    pub fn ensure_loaded(settings: &AppSettings, engine: &Arc<std::sync::RwLock<LlmEngine>>) -> Result<(), String> {
        if !crate::llm::model_store::local_llm_rewrite_configured(settings) {
            return Ok(());
        }
        Self::ensure_local_model_into_engine(settings, engine)
            .map_err(|technical| user_error::localize_llm_error(&technical, settings))
    }

    fn ensure_local_model_into_engine(
        settings: &AppSettings,
        engine: &Arc<std::sync::RwLock<LlmEngine>>,
    ) -> Result<(), String> {
        #[cfg(feature = "local-llm")]
        let target_path = model_path_for(settings, settings.local_llm_model)
            .map_err(|error| error.to_string())?;

        #[cfg(feature = "local-llm")]
        if engine
            .read()
            .map(|guard| guard.loaded_model_path() == Some(target_path.clone()))
            .unwrap_or(false)
        {
            return Ok(());
        }

        #[cfg(not(feature = "local-llm"))]
        if engine
            .read()
            .map(|guard| guard.is_ready())
            .unwrap_or(false)
        {
            return Ok(());
        }

        #[cfg(feature = "local-llm")]
        if let Err(message) =
            ensure_llama_cpu_only_env(settings.local_llm_model, settings.ui_locale)
        {
            return Err(message);
        }

        let loaded = Self::from_settings_for_local_model(settings);
        if !loaded.is_ready() {
            let technical = loaded
                .unload_reason()
                .unwrap_or_else(|| "local LLM could not be loaded".to_string());
            return Err(technical);
        }

        if let Ok(mut guard) = engine.write() {
            if guard.is_ready() {
                guard.unload();
            }
            *guard = loaded;
        }
        Ok(())
    }

    #[cfg(feature = "local-llm")]
    fn loaded_model_path(&self) -> Option<std::path::PathBuf> {
        self.inner.lock().ok().and_then(|state| match &*state {
            LlmEngineState::Unloaded { .. } => None,
            LlmEngineState::Ready { model_path, .. } => Some(model_path.clone()),
        })
    }

    fn from_settings_for_local_model(settings: &AppSettings) -> Self {
        if !cfg!(feature = "local-llm") {
            return Self::unloaded(Some("local LLM is not compiled into this build".to_string()));
        }

        if !selected_model_exists(settings) {
            return Self::unloaded(Some(
                "selected local LLM model is not downloaded".to_string(),
            ));
        }

        #[cfg(feature = "local-llm")]
        {
            let model_path = match resolve_model_path(settings) {
                Ok(path) => path,
                Err(error) => {
                    return Self::unloaded(Some(error.to_string()));
                }
            };

            let profile = load_profile(
                settings.local_llm_model,
                settings.local_llm_n_cpu_moe,
            );
            let use_gpu = llama_use_gpu(settings);
            if settings.local_llm_use_gpu
                && local_llm_gpu_compiled()
                && settings.local_llm_model.requires_cpu_llama_load()
            {
                info!(
                    "local LLM {} ignores GPU setting (CPU load only — avoids Vulkan crashes)",
                    settings.local_llm_model.as_str()
                );
            }
            match Self::spawn_worker(model_path.clone(), profile, use_gpu) {
                Ok(worker) => {
                    info!(
                        "local LLM loaded from {} (gpu={}, mcp_ctx={})",
                        model_path.display(),
                        use_gpu,
                        profile.mcp_n_ctx
                    );
                    Self {
                        inner: Arc::new(Mutex::new(LlmEngineState::Ready {
                            worker,
                            model_path,
                        })),
                    }
                }
                Err(error) => {
                    warn!("failed to load local LLM: {error}");
                    Self::unloaded(Some(error))
                }
            }
        }

        #[cfg(not(feature = "local-llm"))]
        {
            Self::unloaded(Some("local LLM is not compiled into this build".to_string()))
        }
    }

    pub fn unload(&self) {
        let mut guard = match self.inner.lock() {
            Ok(guard) => guard,
            Err(_) => return,
        };

        #[cfg(feature = "local-llm")]
        if let LlmEngineState::Ready { worker, .. } = &*guard {
            worker.shutdown();
        }
        *guard = LlmEngineState::Unloaded {
            reason: Some("local LLM unloaded".to_string()),
        };
    }

    pub fn is_ready(&self) -> bool {
        self.inner.lock().ok().is_some_and(|state| match &*state {
            LlmEngineState::Unloaded { .. } => false,
            #[cfg(feature = "local-llm")]
            LlmEngineState::Ready { .. } => true,
        })
    }

    pub fn unload_reason(&self) -> Option<String> {
        self.inner.lock().ok().and_then(|state| match &*state {
            LlmEngineState::Unloaded { reason } => reason.clone(),
            #[cfg(feature = "local-llm")]
            LlmEngineState::Ready { .. } => None,
        })
    }

    pub async fn prewarm(&self) -> Result<(), String> {
        if !self.is_ready() {
            return Ok(());
        }

        self.complete("Reply with one word.", "OK", LlmCompletionParams::for_prewarm())
            .await?;
        #[cfg(feature = "local-llm")]
        info!("local LLM prewarmed");
        Ok(())
    }

    #[cfg(feature = "local-llm")]
    fn completion_worker_handle(&self) -> Result<LocalLlmWorker, String> {
        let guard = self
            .inner
            .lock()
            .map_err(|_| "local LLM engine lock poisoned".to_string())?;
        match &*guard {
            LlmEngineState::Unloaded { reason } => Err(reason
                .clone()
                .unwrap_or_else(|| "local LLM engine is not loaded".to_string())),
            LlmEngineState::Ready { worker, .. } => Ok(worker.clone_handle()),
        }
    }

    /// Run completion without holding an outer `RwLock` guard across `.await`.
    pub async fn complete_unlocked(
        llm_engine: &Arc<std::sync::RwLock<LlmEngine>>,
        system_prompt: &str,
        user_message: &str,
        params: LlmCompletionParams,
    ) -> Result<String, String> {
        #[cfg(feature = "local-llm")]
        {
            let worker = {
                let engine = llm_engine
                    .read()
                    .map_err(|_| "llm lock poisoned".to_string())?;
                engine.completion_worker_handle()?
            };
            worker.complete(system_prompt, user_message, params).await
        }

        #[cfg(not(feature = "local-llm"))]
        {
            let _ = (system_prompt, user_message, params);
            let engine = llm_engine
                .read()
                .map_err(|_| "llm lock poisoned".to_string())?;
            let guard = engine
                .inner
                .lock()
                .map_err(|_| "local LLM engine lock poisoned".to_string())?;
            match &*guard {
                LlmEngineState::Unloaded { reason } => Err(reason.clone().unwrap_or_else(|| {
                    "local LLM is not compiled into this build".to_string()
                })),
            }
        }
    }

    pub async fn complete(
        &self,
        system_prompt: &str,
        user_message: &str,
        params: LlmCompletionParams,
    ) -> Result<String, String> {
        #[cfg(feature = "local-llm")]
        {
            let worker = self.completion_worker_handle()?;
            worker.complete(system_prompt, user_message, params).await
        }

        #[cfg(not(feature = "local-llm"))]
        {
            let _ = (system_prompt, user_message, params);
            let guard = self
                .inner
                .lock()
                .map_err(|_| "local LLM engine lock poisoned".to_string())?;
            match &*guard {
                LlmEngineState::Unloaded { reason } => Err(reason.clone().unwrap_or_else(|| {
                    "local LLM is not compiled into this build".to_string()
                })),
            }
        }
    }

    #[cfg(feature = "local-llm")]
    fn spawn_worker(
        model_path: std::path::PathBuf,
        profile: LocalLlmLoadProfile,
        use_gpu: bool,
    ) -> Result<LocalLlmWorker, String> {
        let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel(1);
        let (tx, join) = if profile.cpu_only_load {
            LLAMA_VULKAN_DISABLED_AT_START.store(true, std::sync::atomic::Ordering::SeqCst);
            crate::llm::subprocess_worker::spawn_bridge(
                model_path,
                profile,
                use_gpu,
                ready_tx,
            )?
        } else {
            let (tx, rx) = crossbeam_channel::unbounded();
            let model_path_for_thread = model_path.clone();
            let join = std::thread::Builder::new()
                .name("veyro-llm".into())
                .stack_size(STAGE_STACK)
                .spawn(move || worker_main(rx, model_path_for_thread, profile, use_gpu, ready_tx))
                .map_err(|error| format!("failed to spawn local LLM worker: {error}"))?;
            (tx, join)
        };

        match ready_rx.recv_timeout(std::time::Duration::from_secs(180)) {
            Ok(Ok(())) => Ok(LocalLlmWorker {
                tx,
                join: Mutex::new(Some(join)),
            }),
            Ok(Err(technical)) => Err(technical),
            Err(_) => Err("local LLM load timed out after 3 minutes".to_string()),
        }
    }
}

#[cfg(feature = "local-llm")]
impl LocalLlmWorker {
    fn clone_handle(&self) -> Self {
        Self {
            tx: self.tx.clone(),
            join: Mutex::new(None),
        }
    }

    async fn complete(
        &self,
        system_prompt: &str,
        user_message: &str,
        params: LlmCompletionParams,
    ) -> Result<String, String> {
        let (reply_tx, reply_rx) = tokio::sync::oneshot::channel();
        self.tx
            .send(WorkerCommand::Complete {
                system: system_prompt.to_string(),
                user: user_message.to_string(),
                params,
                reply: reply_tx,
            })
            .map_err(|_| "local LLM worker channel closed".to_string())?;

        reply_rx
            .await
            .map_err(|_| "local LLM worker dropped the response".to_string())?
    }

    fn shutdown(&self) {
        let (reply_tx, reply_rx) = std::sync::mpsc::sync_channel(1);
        if self
            .tx
            .send(WorkerCommand::Shutdown { reply: reply_tx })
            .is_ok()
        {
            let _ = reply_rx.recv_timeout(std::time::Duration::from_secs(120));
        }

        if let Ok(mut join) = self.join.lock() {
            if let Some(handle) = join.take() {
                let _ = handle.join();
            }
        }
    }
}

#[cfg(feature = "local-llm")]
fn worker_main(
    rx: crossbeam_channel::Receiver<WorkerCommand>,
    model_path: std::path::PathBuf,
    profile: LocalLlmLoadProfile,
    use_gpu: bool,
    ready_tx: std::sync::mpsc::SyncSender<Result<(), String>>,
) {
    if profile.cpu_only_load {
        // Must be set before the first llama/ggml backend registration (see ggml-backend-reg.cpp).
        std::env::set_var("GGML_DISABLE_VULKAN", "1");
        std::env::set_var("GGML_VK_DISABLE_HOST_VISIBLE_VIDMEM", "1");
    }
    let prefer_gpu = use_gpu && !profile.cpu_only_load && profile.n_gpu_layers > 0;
    let init = build_rewrite_session(&model_path, profile, prefer_gpu);
    let _ = ready_tx.send(init.as_ref().map(|_| ()).map_err(|error| error.clone()));
    let mut session = match init {
        Ok(session) => session,
        Err(error) => {
            warn!("local LLM worker failed to initialize: {error}");
            while let Ok(command) = rx.recv() {
                if let WorkerCommand::Complete { reply, .. } = command {
                    let _ = reply.send(Err(error.clone()));
                }
            }
            return;
        }
    };

    while let Ok(command) = rx.recv() {
        match command {
            WorkerCommand::Complete {
                system,
                user,
                params,
                reply,
            } => {
                let result = run_completion(&mut session, &system, &user, params);
                let _ = reply.send(result);
            }
            WorkerCommand::Shutdown { reply } => {
                let _ = reply.send(());
                break;
            }
        }
    }
}

#[cfg(feature = "local-llm")]
pub(crate) fn build_rewrite_session(
    model_path: &std::path::Path,
    profile: LocalLlmLoadProfile,
    prefer_gpu: bool,
) -> Result<LoadedLlmSession, String> {
    if profile.cpu_only_load {
        return try_build_rewrite_session(model_path, profile, false);
    }
    if prefer_gpu && local_llm_gpu_compiled() {
        match try_build_rewrite_session(model_path, profile, true) {
            Ok(session) => {
                info!("local LLM model loaded with GPU acceleration");
                return Ok(session);
            }
            Err(error) => {
                warn!("local LLM GPU load failed ({error})");
                let max_moe = LocalLlmLoadProfile {
                    moe_cpu_layers: Some(128),
                    ..profile
                };
                if max_moe.moe_cpu_layers != profile.moe_cpu_layers {
                    match try_build_rewrite_session(model_path, max_moe, true) {
                        Ok(session) => {
                            info!("local LLM model loaded with GPU (MoE blocks on CPU)");
                            return Ok(session);
                        }
                        Err(retry_error) => {
                            warn!(
                                "local LLM GPU load with MoE CPU offload failed ({retry_error}); retrying on CPU"
                            );
                        }
                    }
                } else {
                    warn!("retrying on CPU");
                }
            }
        }
    }

    try_build_rewrite_session(model_path, profile, false)
}

#[cfg(feature = "local-llm")]
fn try_build_rewrite_session(
    model_path: &std::path::Path,
    profile: LocalLlmLoadProfile,
    use_gpu: bool,
) -> Result<LoadedLlmSession, String> {
    use llama_cpp_2::context::params::LlamaContextParams;
    use llama_cpp_2::model::params::LlamaModelParams;
    use llama_cpp_2::model::LlamaModel;
    use std::pin::pin;

    if profile.cpu_only_load {
        if LLAMA_BACKEND.get().is_some()
            && !LLAMA_VULKAN_DISABLED_AT_START.load(std::sync::atomic::Ordering::SeqCst)
        {
            return Err(
                "localLlm.user|Fully quit Veyro and start again before gpt-oss 20B. \
                 Another local model already initialized the GPU backend in this session."
                    .to_string(),
            );
        }
        prepare_llama_process_env_for_model(LlmModelKind::GptOss20b);
        if crate::llm::vulkan_backend::active_vulkan_backend_libraries_present() {
            return Err(
                "localLlm.user|Could not quarantine ggml-vulkan.dll (file in use). \
                 Exit all Veyro instances, delete ggml-vulkan.dll next to veyro.exe, then restart."
                    .to_string(),
            );
        }
    }

    let backend = shared_llama_backend()?;

    let base = if use_gpu {
        LlamaModelParams::default().with_n_gpu_layers(profile.n_gpu_layers)
    } else {
        LlamaModelParams::default().with_n_gpu_layers(0)
    };
    let mut model_params = pin!(base);
    let mut buft_override_patterns = Vec::new();
    if profile.cpu_only_load {
        apply_cpu_only_tensor_overrides(model_params.as_mut(), &mut buft_override_patterns)?;
    } else if let Some(n) = profile.moe_cpu_layers.filter(|value| *value > 0) {
        for pattern in moe_cpu_layer_patterns(n) {
            push_cpu_buft_override(
                model_params.as_mut(),
                &mut buft_override_patterns,
                &pattern,
            )?;
        }
    }

    let model = LlamaModel::load_from_file(
        backend,
        model_path,
        model_params.as_ref().get_ref(),
    )
    .map_err(|error| format!("failed to load GGUF model: {error}"))?;

    // Keep the long-lived worker context at rewrite size; MCP steps allocate their own n_ctx.
    let worker_n_ctx = profile.rewrite_n_ctx;
    let rewrite = RewriteSession::try_new(model, |model| {
        let n_ctx = NonZeroU32::new(worker_n_ctx).expect("non-zero context");
        let ctx_params = LlamaContextParams::default().with_n_ctx(Some(n_ctx));
        model
            .new_context(shared_llama_backend()?, ctx_params)
            .map_err(|error| format!("failed to create llama context: {error}"))
    })
    .map_err(|error| format!("failed to build llama session: {error}"))?;

    Ok(LoadedLlmSession { rewrite, profile })
}

#[cfg(feature = "local-llm")]
fn push_cpu_buft_override(
    mut model_params: std::pin::Pin<&mut llama_cpp_2::model::params::LlamaModelParams>,
    storage: &mut Vec<std::ffi::CString>,
    pattern: &str,
) -> Result<(), String> {
    storage.push(
        std::ffi::CString::new(pattern)
            .map_err(|error| format!("invalid CPU override pattern: {error}"))?,
    );
    model_params
        .as_mut()
        .add_cpu_buft_override(storage.last().expect("override pattern storage"));
    Ok(())
}

#[cfg(feature = "local-llm")]
fn apply_cpu_only_tensor_overrides(
    mut model_params: std::pin::Pin<&mut llama_cpp_2::model::params::LlamaModelParams>,
    storage: &mut Vec<std::ffi::CString>,
) -> Result<(), String> {
    model_params.as_mut().add_cpu_moe_override();
    for prefix in ["token_embd", "output", "norm", "rope", "attn", "ffn_gate", "ffn_up", "ffn_down"] {
        push_cpu_buft_override(model_params.as_mut(), storage, prefix)?;
    }
    for pattern in moe_cpu_layer_patterns(128) {
        push_cpu_buft_override(model_params.as_mut(), storage, &pattern)?;
    }
    Ok(())
}

#[cfg(feature = "local-llm")]
pub(crate) fn run_completion(
    loaded: &mut LoadedLlmSession,
    system_prompt: &str,
    user_message: &str,
    params: LlmCompletionParams,
) -> Result<String, String> {
    use llama_cpp_2::context::params::LlamaContextParams;

    let n_ctx = params.context_n_ctx(&loaded.profile);

    if params.use_gec_context || params.use_mcp_context {
        let n_ctx_nonzero = NonZeroU32::new(n_ctx).expect("non-zero context");
        let ctx_params = LlamaContextParams::default().with_n_ctx(Some(n_ctx_nonzero));
        let model = loaded.rewrite.borrow_model();
        let backend = shared_llama_backend()?;
        let mut ctx = model
            .new_context(backend, ctx_params)
            .map_err(|error| format!("failed to create llama context: {error}"))?;
        return complete_with_context(
            model,
            &mut ctx,
            system_prompt,
            user_message,
            params,
            n_ctx,
        );
    }

    loaded.rewrite.with_mut(|fields| {
        fields.context.clear_kv_cache();
        complete_with_context(
            fields.model,
            fields.context,
            system_prompt,
            user_message,
            params,
            n_ctx,
        )
    })
}

#[cfg(feature = "local-llm")]
fn complete_with_context(
    model: &llama_cpp_2::model::LlamaModel,
    ctx: &mut llama_cpp_2::context::LlamaContext<'_>,
    system_prompt: &str,
    user_message: &str,
    params: LlmCompletionParams,
    n_ctx: u32,
) -> Result<String, String> {
    use llama_cpp_2::llama_batch::LlamaBatch;
    use llama_cpp_2::model::LlamaChatMessage;
    use llama_cpp_2::sampling::LlamaSampler;

    let template = model
        .chat_template(None)
        .map_err(|error| format!("model chat template unavailable: {error}"))?;

    let messages = [
        LlamaChatMessage::new("system".to_string(), system_prompt.to_string())
            .map_err(|error| format!("invalid system message: {error}"))?,
        LlamaChatMessage::new("user".to_string(), user_message.to_string())
            .map_err(|error| format!("invalid user message: {error}"))?,
    ];

    let mut prompt = model
        .apply_chat_template(&template, &messages, true)
        .map_err(|error| format!("failed to apply chat template: {error}"))?;

    if params.disable_thinking {
        append_no_think_prefill(&mut prompt);
    }

    let vocab = model.vocab();
    let tokens = vocab.tokenize(prompt.as_bytes(), true, true);

    let prompt_len = tokens.len() as u32;
    const KV_MARGIN: u32 = 16;
    if prompt_len >= n_ctx.saturating_sub(KV_MARGIN) {
        return Err(format!(
            "prompt exceeds local LLM context window ({n_ctx} tokens)"
        ));
    }

    let max_gen = params
        .max_tokens
        .min(n_ctx.saturating_sub(prompt_len).saturating_sub(KV_MARGIN));
    if max_gen == 0 {
        return Err(format!(
            "prompt leaves no room for generation in {n_ctx}-token context (prompt ~{prompt_len} tokens)"
        ));
    }

    let mut batch = LlamaBatch::new(n_ctx as usize, 1);
    let mut n_cur = decode_prompt_in_batches(ctx, &mut batch, &tokens)?;

    let seed = 1234;
    let mut sampler = if params.temperature <= 0.0 {
        LlamaSampler::chain_simple([LlamaSampler::greedy()])
    } else {
        LlamaSampler::chain_simple([
            LlamaSampler::dist(seed),
            LlamaSampler::temp(params.temperature),
            LlamaSampler::greedy(),
        ])
    };

    let mut decoder = encoding_rs::UTF_8.new_decoder();
    let mut output = String::new();
    let mut piece_bytes = Vec::new();
    let mut utf8_carry = Vec::new();

    clear_generation_abort();
    for _ in 0..max_gen {
        if LLM_GENERATION_ABORT.load(std::sync::atomic::Ordering::Relaxed) {
            return Err("local LLM generation aborted".to_string());
        }
        if n_cur as u32 >= n_ctx.saturating_sub(1) {
            break;
        }

        let token = sampler.sample(ctx, batch.n_tokens() - 1);
        sampler.accept(token);

        if vocab.is_eog(token) {
            break;
        }

        piece_bytes.clear();
        piece_bytes.append(&mut utf8_carry);
        vocab.token_to_piece_into(token, &mut piece_bytes, true, None);
        if token_piece_is_vocab_artifact(&piece_bytes) {
            batch.clear();
            batch
                .add(token, n_cur, &[0], true)
                .map_err(|error| format!("failed to append generated token: {error}"))?;
            n_cur += 1;
            ctx.decode(&mut batch)
                .map_err(|error| format!("llama decode failed during generation: {error}"))?;
            continue;
        }
        let (result, read, had_errors) =
            decoder.decode_to_string(&piece_bytes, &mut output, false);
        if had_errors {
            warn!("local LLM generation UTF-8 gap at token (continuing): {result:?}");
            if read < piece_bytes.len() {
                utf8_carry.extend_from_slice(&piece_bytes[read..]);
            }
            batch.clear();
            batch
                .add(token, n_cur, &[0], true)
                .map_err(|error| format!("failed to append generated token: {error}"))?;
            n_cur += 1;
            ctx.decode(&mut batch)
                .map_err(|error| format!("llama decode failed during generation: {error}"))?;
            continue;
        }
        if read < piece_bytes.len() {
            utf8_carry.extend_from_slice(&piece_bytes[read..]);
        }

        if LLM_GENERATION_ABORT.load(std::sync::atomic::Ordering::Relaxed) {
            return Err("local LLM generation aborted".to_string());
        }
        batch.clear();
        batch
            .add(token, n_cur, &[0], true)
            .map_err(|error| format!("failed to append generated token: {error}"))?;
        n_cur += 1;

        ctx.decode(&mut batch)
            .map_err(|error| format!("llama decode failed during generation: {error}"))?;
    }

    if !utf8_carry.is_empty() {
        let (_, _, had_errors) = decoder.decode_to_string(&utf8_carry, &mut output, true);
        if had_errors {
            warn!("local LLM generation: trailing UTF-8 flush had gaps (continuing)");
        }
    } else {
        let (_, _, had_errors) = decoder.decode_to_string(&[], &mut output, true);
        if had_errors {
            warn!("local LLM generation: UTF-8 decoder flush had gaps (continuing)");
        }
    }

    Ok(output.trim().to_string())
}

#[cfg(feature = "local-llm")]
fn token_piece_is_vocab_artifact(piece: &[u8]) -> bool {
    if piece.is_empty() {
        return false;
    }
    let Ok(text) = std::str::from_utf8(piece) else {
        return false;
    };
    let trimmed = text.trim();
    matches!(
        trimmed,
        "<unk>" | "<UNK>" | "{UNK]" | "[UNK]" | "▁"
    ) || trimmed.contains("[UNK]")
        || trimmed.contains("{UNK]")
}

#[cfg(feature = "local-llm")]
fn decode_prompt_in_batches(
    ctx: &mut llama_cpp_2::context::LlamaContext<'_>,
    batch: &mut llama_cpp_2::llama_batch::LlamaBatch,
    tokens: &[llama_cpp_2::token::LlamaToken],
) -> Result<i32, String> {
    let n_batch = ctx.n_batch().max(1) as usize;
    let prompt_len = tokens.len();
    let last_prompt_index = prompt_len.saturating_sub(1);
    let mut processed = 0usize;

    while processed < prompt_len {
        let chunk_end = (processed + n_batch).min(prompt_len);
        batch.clear();
        for (chunk_idx, token) in tokens[processed..chunk_end].iter().enumerate() {
            let global_index = processed + chunk_idx;
            batch
                .add(
                    *token,
                    global_index as i32,
                    &[0],
                    global_index == last_prompt_index,
                )
                .map_err(|error| format!("failed to build llama batch: {error}"))?;
        }
        ctx.decode(batch)
            .map_err(|error| format!("llama decode failed: {error}"))?;
        processed = chunk_end;
    }

    Ok(prompt_len as i32)
}

#[cfg(feature = "local-llm")]
fn append_no_think_prefill(prompt: &mut String) {
    const THINK_OPEN: &str = concat!("<", "think", ">");
    const THINK_CLOSE: &str = concat!("<", "/", "think", ">");
    const EMPTY_THINK_BLOCK: &str = concat!("\n\n<", "think", ">\n\n<", "/", "think", ">\n\n");
    const REDACTED_OPEN: &str = concat!("<", "redacted_thinking", ">");
    const REDACTED_CLOSE: &str = concat!("<", "/", "redacted_thinking", ">");
    const EMPTY_REDACTED_BLOCK: &str =
        concat!("\n\n<", "redacted_thinking", ">\n\n<", "/", "redacted_thinking", ">\n\n");

    for (open, close, _empty_block) in [
        (THINK_OPEN, THINK_CLOSE, EMPTY_THINK_BLOCK),
        (REDACTED_OPEN, REDACTED_CLOSE, EMPTY_REDACTED_BLOCK),
    ] {
        if prompt.trim_end().ends_with(close) {
            continue;
        }
        if let Some(open_idx) = prompt.rfind(open) {
            let tail = &prompt[open_idx + open.len()..];
            if !tail.contains(close) {
                prompt.push_str(close);
                return;
            }
        }
    }

    if !prompt.contains(THINK_CLOSE) {
        prompt.push_str(EMPTY_THINK_BLOCK);
    }
}

#[cfg(all(test, feature = "local-llm"))]
mod tests {
    use super::append_no_think_prefill;

    const THINK_OPEN: &str = concat!("<", "think", ">");
    const THINK_CLOSE: &str = concat!("<", "/", "think", ">");

    #[test]
    fn appends_empty_think_block_when_missing() {
        let mut prompt = "<|im_start|>assistant\n".to_string();
        append_no_think_prefill(&mut prompt);
        assert!(prompt.contains(THINK_OPEN));
        assert!(prompt.contains(THINK_CLOSE));
    }

    #[test]
    fn closes_open_think_block_without_duplicating() {
        let mut prompt = format!("<|im_start|>assistant\n{THINK_OPEN}\n");
        append_no_think_prefill(&mut prompt);
        assert!(prompt.ends_with(THINK_CLOSE));
        assert_eq!(prompt.matches(THINK_OPEN).count(), 1);
    }
}
