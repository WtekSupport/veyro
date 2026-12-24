pub mod engine;
pub mod load_profile;
pub mod model_store;
pub mod user_error;
#[cfg(feature = "local-llm")]
pub mod subprocess_worker;
#[cfg(feature = "local-llm")]
mod vulkan_backend;

#[cfg(feature = "local-llm")]
pub use subprocess_worker::LLM_SUBPROCESS_WORKER_ARG;

pub use engine::LlmEngine;
pub use model_store::{
    ai_rewrite_available, default_models_dir, list_models, model_exists, model_path_for,
    resolve_model_path, resolve_models_dir, selected_model_exists, DownloadProgress, LlmModelInfo,
};
