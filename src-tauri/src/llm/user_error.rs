use crate::i18n;
use crate::settings::{AppSettings, LlmModelKind, UiLocale};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalLlmFailureKind {
    ModelNotDownloaded,
    InsufficientGpuVram,
    InsufficientSystemMemory,
    ContextTooLarge,
    GenerationFailed,
    Generic,
}

pub fn classify_local_llm_failure(
    detail: &str,
    use_gpu: bool,
    model: LlmModelKind,
) -> LocalLlmFailureKind {
    let use_gpu = use_gpu && !model.requires_cpu_llama_load();
    let lower = detail.to_ascii_lowercase();

    if lower.contains("not downloaded")
        || lower.contains("could not be located")
        || lower.contains("not found on disk")
    {
        return LocalLlmFailureKind::ModelNotDownloaded;
    }

    if lower.contains("context window")
        || lower.contains("prompt exceeds")
        || lower.contains("no room for generation")
    {
        return LocalLlmFailureKind::ContextTooLarge;
    }

    if lower.contains("chat template")
        || lower.contains("apply chat template")
        || lower.contains("invalid system message")
        || lower.contains("invalid user message")
        || lower.contains("empty completion")
        || lower.contains("worker channel closed")
        || lower.contains("worker dropped the response")
        || lower.contains("engine is not loaded")
        || lower.contains("utf-8")
        || lower.contains("decode generated token")
        || lower.contains("llama decode failed during generation")
    {
        return LocalLlmFailureKind::GenerationFailed;
    }

    let gpu_memory_hint = lower.contains("vulkan")
        || lower.contains("cuda")
        || lower.contains("erroroutofdevicememory")
        || lower.contains("out of device memory")
        || lower.contains("unable to allocate vulkan")
        || lower.contains("ggml_vulkan")
        || lower.contains("devicememory")
        || (lower.contains("allocate") && lower.contains("buffer"));

    let generic_memory_hint = lower.contains("out of memory")
        || lower.contains("oom")
        || lower.contains("null result from llama")
        || lower.contains("failed to load gguf")
        || lower.contains("failed to create llama context")
        || lower.contains("failed to build llama session")
        || lower.contains("llama decode failed");

    if gpu_memory_hint || (use_gpu && generic_memory_hint) {
        return LocalLlmFailureKind::InsufficientGpuVram;
    }

    if generic_memory_hint {
        return LocalLlmFailureKind::InsufficientSystemMemory;
    }

    LocalLlmFailureKind::Generic
}

pub fn localize_llm_error(detail: &str, settings: &AppSettings) -> String {
    let kind = classify_local_llm_failure(
        detail,
        settings.local_llm_use_gpu,
        settings.local_llm_model,
    );
    user_message_for_kind(kind, settings)
}

pub fn mcp_llm_user_message(detail: &str, settings: &AppSettings) -> String {
    if detail.starts_with("tools.mcpVoiceConsole.") {
        return detail.to_string();
    }
    format!(
        "localLlm.user|{}",
        user_message_for_kind(
            classify_local_llm_failure(
                detail,
                settings.local_llm_use_gpu,
                settings.local_llm_model,
            ),
            settings,
        )
    )
}

pub fn llama_vulkan_already_initialized_message(locale: UiLocale) -> String {
    format!(
        "localLlm.user|{}",
        i18n::translate(locale, "localLlm.error.restartAfterVulkan", &[])
    )
}

pub fn llama_vulkan_dll_still_present_message(locale: UiLocale) -> String {
    format!(
        "localLlm.user|{}",
        i18n::translate(locale, "localLlm.error.vulkanDllInUse", &[])
    )
}

pub fn is_mcp_user_llm_message(message: &str) -> bool {
    message.starts_with("localLlm.user|") || message.starts_with("tools.mcpVoiceConsole.llm")
}

fn user_message_for_kind(kind: LocalLlmFailureKind, settings: &AppSettings) -> String {
    let locale = settings.ui_locale;
    let model = model_label(settings.local_llm_model, locale);
    let size_gb = format_size_gb(settings.local_llm_model.approx_size_mb());
    let key = match kind {
        LocalLlmFailureKind::ModelNotDownloaded => "localLlm.error.modelNotDownloaded",
        LocalLlmFailureKind::InsufficientGpuVram if settings.local_llm_model.uses_moe_cpu_layer_offload() => {
            "localLlm.error.insufficientVramGpuMoe"
        }
        LocalLlmFailureKind::InsufficientGpuVram => "localLlm.error.insufficientVramGpu",
        LocalLlmFailureKind::InsufficientSystemMemory => "localLlm.error.insufficientRam",
        LocalLlmFailureKind::ContextTooLarge => "localLlm.error.contextTooLarge",
        LocalLlmFailureKind::GenerationFailed => "localLlm.error.generationFailed",
        LocalLlmFailureKind::Generic => "localLlm.error.loadFailed",
    };
    i18n::translate(
        locale,
        key,
        &[("model", &model), ("sizeGb", &size_gb)],
    )
}

fn model_label(kind: LlmModelKind, locale: UiLocale) -> String {
    i18n::translate(locale, kind.plate_i18n_key(), &[])
}

fn format_size_gb(size_mb: u32) -> String {
    if size_mb >= 1000 {
        format!("{:.1}", f64::from(size_mb) / 1000.0)
    } else {
        format!("{size_mb}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_vulkan_oom() {
        assert_eq!(
            classify_local_llm_failure(
                "ggml_vulkan: ErrorOutOfDeviceMemory",
                true,
                LlmModelKind::Qwen25_7B,
            ),
            LocalLlmFailureKind::InsufficientGpuVram
        );
    }

    #[test]
    fn classifies_null_llama_result_with_gpu_as_vram() {
        assert_eq!(
            classify_local_llm_failure(
                "failed to load GGUF model: null result from llama cpp",
                true,
                LlmModelKind::Qwen25_7B,
            ),
            LocalLlmFailureKind::InsufficientGpuVram
        );
    }

    #[test]
    fn classifies_null_llama_result_without_gpu_as_ram() {
        assert_eq!(
            classify_local_llm_failure(
                "failed to load GGUF model: null result from llama cpp",
                false,
                LlmModelKind::GptOss20b,
            ),
            LocalLlmFailureKind::InsufficientSystemMemory
        );
    }

    #[test]
    fn gpt_oss_treats_gpu_flag_as_cpu_for_classification() {
        assert_eq!(
            classify_local_llm_failure(
                "failed to load GGUF model: null result from llama cpp",
                true,
                LlmModelKind::GptOss20b,
            ),
            LocalLlmFailureKind::InsufficientSystemMemory
        );
    }

    #[test]
    fn classifies_utf8_generation_decode_as_generation_failed() {
        assert_eq!(
            classify_local_llm_failure(
                "incomplete UTF-8 decode for generated token",
                true,
                LlmModelKind::TLiteIt21,
            ),
            LocalLlmFailureKind::GenerationFailed
        );
    }
}
