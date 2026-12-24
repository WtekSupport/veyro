use std::collections::HashSet;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use tracing::{info, warn};

use crate::llm::engine::{LlmCompletionParams, LlmEngine};
use crate::llm::user_error;
use crate::network::openai_error::OpenAiError;
use crate::network::retry::RetryConfig;
use crate::settings::secrets;
use crate::settings::{AppSettings, LlmModelKind, TextProcessingMode, TextRewriteProvider, UiLocale};
use crate::text::elevated_speech::{contains_profanity, STRONGER_ELEVATION_SUFFIX};
use crate::text::gec_prompt::gec_system_prompt;
use crate::text::normalize::{
    apply_basic_cleanup, apply_optimization_paragraphs, dedupe_near_duplicate_passages,
    ensure_spaces_after_punctuation,
};
use crate::text::optimization_prompt::{
    format_optimization_user_message, format_protected_terms_section,
    local_profanity_cleanup_system_prompt, optimization_system_prompt_for_local_model,
    STRONGER_OPTIMIZATION_SUFFIX,
};
use crate::text::skill::load_skill_body;

const OPENAI_CHAT_COMPLETIONS_URL: &str = "https://api.openai.com/v1/chat/completions";
const AI_REWRITE_MODEL: &str = "gpt-4.1-mini";
const OPTIMIZATION_TEMPERATURE: f32 = 0.15;
const OPTIMIZATION_RETRY_TEMPERATURE: f32 = 0.25;
const CUSTOM_SKILL_TEMPERATURE: f32 = 0.15;
const CUSTOM_SKILL_RETRY_TEMPERATURE: f32 = 0.25;
const TOP_P: f32 = 1.0;
const SIMILARITY_RETRY_THRESHOLD: f64 = 0.82;
const STRONGER_CUSTOM_SKILL_SUFFIX: &str = r#"Предыдущий результат был слишком близок к сырой диктовке. Перепиши СИЛЬНЕЕ, строго следуя инструкциям выше."#;
const LOCAL_CUSTOM_SKILL_DIRECT_SYSTEM: &str = "Apply the instructions in the user message to the dictation text. Reply with only the transformed result — no reasoning, no labels, no markdown fences.";

#[derive(Debug, thiserror::Error)]
pub enum RewriteError {
    #[error("{0}")]
    OpenAi(#[from] OpenAiError),
    #[error("{0}")]
    Local(String),
}

impl RewriteError {
    pub fn user_message(&self, locale: UiLocale) -> String {
        match self {
            Self::OpenAi(error) => error.user_message(locale),
            Self::Local(message) => message.clone(),
        }
    }
}

#[derive(Serialize, specta::Type)]
struct ChatRequest<'a> {
    model: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    temperature: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    top_p: Option<f32>,
    messages: Vec<ChatMessage<'a>>,
}

fn model_disallows_sampling_params(model: &str) -> bool {
    let lower = model.trim().to_ascii_lowercase();
    lower.starts_with("gpt-5")
        || lower.starts_with("o1")
        || lower.starts_with("o3")
        || lower.starts_with("o4")
}

#[derive(Serialize, specta::Type)]
struct ChatMessage<'a> {
    role: &'a str,
    content: &'a str,
}

#[derive(Deserialize, specta::Type)]
struct ChatResponse {
    choices: Vec<ChatChoice>,
}

#[derive(Deserialize, specta::Type)]
struct ChatChoice {
    message: ChatChoiceMessage,
}

#[derive(Deserialize, specta::Type)]
struct ChatChoiceMessage {
    content: Option<String>,
}

struct RewriteRequestConfig {
    model: &'static str,
    temperature: f32,
    system_prompt: String,
    use_gec_params: bool,
}

pub struct RewriteOutcome {
    pub text: String,
    pub used_fallback: bool,
    pub fallback_reason: Option<String>,
}

pub async fn rewrite_transcription(
    raw: &str,
    mode: TextProcessingMode,
    settings: &AppSettings,
    ai_rewrite_skill: Option<&str>,
    http: &Client,
    llm_engine: &LlmEngine,
    protected_terms: &[String],
) -> Result<RewriteOutcome, RewriteError> {
    let ui_locale = settings.ui_locale;
    // Broken/empty custom skills must not block AI rewrite: fall back to Optimization.
    let mode = if mode.requires_custom_skill()
        && !crate::text::skill::is_skill_body_usable(ai_rewrite_skill)
    {
        warn!(
            "custom skill unavailable ({}); falling back to optimization",
            ai_rewrite_skill.unwrap_or("")
        );
        TextProcessingMode::Optimization
    } else {
        mode
    };
    let result = match settings.text_rewrite_provider {
        TextRewriteProvider::Openai => {
            rewrite_with_openai(
                raw,
                mode,
                ai_rewrite_skill,
                &settings.openai_rewrite_model,
                settings.local_llm_model,
                settings.emulate_enter,
                protected_terms,
                http,
            )
            .await
        }
        TextRewriteProvider::Local => {
            rewrite_with_local_llm(
                raw,
                mode,
                ai_rewrite_skill,
                settings,
                llm_engine,
                protected_terms,
            )
            .await
        }
    };

    match result {
        Ok(text) if text.trim().is_empty() && !raw.trim().is_empty() => {
            warn!("text rewrite returned empty output after sanitize");
            Ok(RewriteOutcome {
                text: apply_basic_cleanup(raw),
                used_fallback: true,
                fallback_reason: Some(
                    user_error::localize_llm_error(
                        &"local LLM produced no usable text (often thinking-only output)".to_string(),
                        settings,
                    ),
                ),
            })
        }
        Ok(text) => Ok(RewriteOutcome {
            text,
            used_fallback: false,
            fallback_reason: None,
        }),
        Err(error) => {
            warn!("text rewrite failed, falling back to basic cleanup: {error}");
            Ok(RewriteOutcome {
                text: apply_basic_cleanup(raw),
                used_fallback: true,
                fallback_reason: Some(error.user_message(ui_locale)),
            })
        }
    }
}

async fn rewrite_with_local_llm(
    raw: &str,
    mode: TextProcessingMode,
    ai_rewrite_skill: Option<&str>,
    settings: &AppSettings,
    llm_engine: &LlmEngine,
    protected_terms: &[String],
) -> Result<String, RewriteError> {
    let skill_body = if mode.requires_custom_skill() {
        Some(
            load_skill_body(ai_rewrite_skill)
                .map_err(|error| RewriteError::Local(error.to_string()))?
                .filter(|value| !value.trim().is_empty())
                .ok_or_else(|| RewriteError::Local("custom skill is missing".to_string()))?,
        )
    } else {
        None
    };

    let config = rewrite_request_config(
        mode,
        skill_body.as_deref(),
        settings.local_llm_model,
        settings.emulate_enter,
        protected_terms,
    )?;
    let user_message = format_local_rewrite_user_message(raw, mode, settings.local_llm_model);
    let system_prompt = local_llm_system_prompt(&config.system_prompt, settings.local_llm_model);
    let completion_params = if config.use_gec_params {
        LlmCompletionParams::for_gec()
    } else if mode == TextProcessingMode::Optimization {
        local_optimization_completion_params(config.temperature, raw, settings.local_llm_model)
    } else if mode == TextProcessingMode::CustomSkill {
        local_custom_skill_completion_params(config.temperature, raw, settings.local_llm_model)
    } else {
        LlmCompletionParams::for_rewrite(config.temperature, settings.local_llm_model)
    };

    let heavy_rewrite = settings.local_llm_model.is_heavy_local_text_rewrite();
    let first_raw = local_llm_complete(
        llm_engine,
        settings,
        &system_prompt,
        &user_message,
        completion_params,
    )
    .await?;
    let first = pick_sanitized_rewrite_output(&first_raw);
    let mut result = first.clone();
    let mut retry_raw_storage: Option<String> = None;

    let mut needs_retry = !config.use_gec_params
        && is_ai_rewrite_mode(mode)
        && (first.trim().is_empty() || needs_mode_retry(mode, raw, &first));
    if heavy_rewrite && mode == TextProcessingMode::CustomSkill {
        needs_retry = first.trim().is_empty();
    }
    if mode == TextProcessingMode::Optimization
        && !config.use_gec_params
        && token_jaccard_similarity(raw, &first) > 0.88
    {
        needs_retry = true;
    }

    if needs_retry {
        if mode == TextProcessingMode::Optimization {
            warn!("local LLM optimization rewrite off-contract, retrying with stronger prompt");
        } else {
            warn!("local LLM rewrite too close to raw dictation, retrying with stronger prompt");
        }
        let retry_config = RewriteRequestConfig {
            temperature: retry_temperature(mode),
            system_prompt: stronger_rewrite_prompt(mode, &config.system_prompt),
            model: config.model,
            use_gec_params: false,
        };
        let retry_system_prompt = if mode == TextProcessingMode::CustomSkill {
            local_llm_system_prompt(
                &format!(
                    "{}\n\nReply with ONLY the transformed text required by the skill above. \
                     No chain-of-thought, no reasoning tags, no explanations.",
                    config.system_prompt.trim()
                ),
                settings.local_llm_model,
            )
        } else {
            local_llm_system_prompt(&retry_config.system_prompt, settings.local_llm_model)
        };
        let retry_params = if mode == TextProcessingMode::Optimization {
            local_optimization_completion_params(
                retry_config.temperature,
                raw,
                settings.local_llm_model,
            )
        } else if mode == TextProcessingMode::CustomSkill {
            local_custom_skill_completion_params(
                retry_config.temperature,
                raw,
                settings.local_llm_model,
            )
        } else {
            LlmCompletionParams::for_rewrite(retry_config.temperature, settings.local_llm_model)
        };
        let retry_raw = local_llm_complete(
            llm_engine,
            settings,
            &retry_system_prompt,
            &user_message,
            retry_params.clone(),
        )
        .await?;
        retry_raw_storage = Some(retry_raw.clone());
        let retry = pick_sanitized_rewrite_output(&retry_raw);
        if retry.trim().is_empty() && !retry_raw.trim().is_empty() {
            warn!("local LLM rewrite retry was reasoning-only after sanitize");
        }
        if !retry.trim().is_empty()
            && mode == TextProcessingMode::CustomSkill
            && custom_skill_transform_applied(raw, &retry)
        {
            info!(
                "local LLM custom skill retry applied (raw {} chars -> {} chars)",
                raw.chars().count(),
                retry.chars().count()
            );
            result = retry;
        } else if !retry.trim().is_empty() && rewrite_improved_for_mode(mode, raw, &first, &retry) {
            info!(
                "local LLM rewrite retry applied (raw {} chars -> {} chars)",
                raw.chars().count(),
                retry.chars().count()
            );
            result = retry;
        } else if !retry.trim().is_empty()
            && token_jaccard_similarity(raw, &retry) > token_jaccard_similarity(raw, &first)
        {
            result = retry;
        } else if !heavy_rewrite
            && retry.trim().is_empty()
            && (first.trim().is_empty()
                || (mode == TextProcessingMode::CustomSkill && needs_mode_retry(mode, raw, &first)))
        {
            warn!("local LLM rewrite retry empty; trying plain skill pass");
            let plain = local_llm_complete(
                llm_engine,
                settings,
                &system_prompt,
                &user_message,
                retry_params,
            )
            .await?;
            let plain = pick_sanitized_rewrite_output(&plain);
            if !plain.trim().is_empty() {
                result = plain;
            }
        }
    }

    let wants_custom_skill_direct = result.trim().is_empty()
        || (!heavy_rewrite && needs_custom_skill_retry(raw, &result))
        || (heavy_rewrite && !custom_skill_transform_applied(raw, &result));
    if mode == TextProcessingMode::CustomSkill && wants_custom_skill_direct {
        if let Some(skill) = skill_body.as_deref() {
        warn!("local LLM custom skill: trying rules-in-user layout");
        let direct_user = format_local_custom_skill_direct_user_message(skill, raw);
        let direct_system = local_llm_system_prompt(
            LOCAL_CUSTOM_SKILL_DIRECT_SYSTEM,
            settings.local_llm_model,
        );
        let direct_params =
            local_custom_skill_completion_params(0.05, raw, settings.local_llm_model);
        match local_llm_complete(
            llm_engine,
            settings,
            &direct_system,
            &direct_user,
            direct_params,
        )
        .await
        {
            Ok(direct_raw) => {
                let direct = pick_sanitized_rewrite_output(&direct_raw);
                if !direct.trim().is_empty()
                    && (result.trim().is_empty()
                        || custom_skill_transform_applied(raw, &direct)
                        || token_jaccard_similarity(raw, &direct)
                            < token_jaccard_similarity(raw, &result))
                {
                    info!(
                        "local LLM custom skill direct layout applied (raw {} chars -> {} chars)",
                        raw.chars().count(),
                        direct.chars().count()
                    );
                    result = direct;
                } else if direct.trim().is_empty() && !direct_raw.trim().is_empty() {
                    warn!(
                        "local LLM custom skill direct layout empty after sanitize (raw {} chars)",
                        direct_raw.chars().count()
                    );
                }
            }
            Err(error) => warn!("local LLM custom skill direct layout failed: {error}"),
        }
        }
    }

    let mut finalized = finalize_mode_output(mode, raw, &result);
    if finalized.trim().is_empty() || (mode == TextProcessingMode::CustomSkill && needs_custom_skill_retry(raw, &finalized))
    {
        for candidate in std::iter::once(&first_raw).chain(retry_raw_storage.as_ref()) {
            let recovered = fallback_from_raw_llm_output(candidate);
            if recovered.trim().is_empty() {
                continue;
            }
            if mode != TextProcessingMode::CustomSkill
                || custom_skill_transform_applied(raw, &recovered)
                || token_jaccard_similarity(raw, &recovered) < SIMILARITY_RETRY_THRESHOLD
            {
                warn!(
                    "local LLM rewrite: recovered {} chars from raw generation after sanitize",
                    recovered.chars().count()
                );
                finalized = finalize_mode_output(mode, raw, &recovered);
                break;
            }
        }
    }
    if mode == TextProcessingMode::Optimization
        && (contains_profanity(&finalized) || output_needs_local_tone_cleanup(raw, &finalized))
    {
        match local_profanity_cleanup_pass(
            &finalized,
            settings,
            llm_engine,
            protected_terms,
        )
        .await
        {
            Ok(cleaned) => {
                if !cleaned.trim().is_empty() {
                let cleaned = finalize_mode_output(mode, raw, &cleaned);
                if !contains_profanity(&cleaned)
                    || token_jaccard_similarity(&finalized, &cleaned) < 0.98
                {
                    info!("local LLM profanity/tone cleanup pass applied");
                    finalized = cleaned;
                }
                }
            }
            Err(error) => warn!("local LLM profanity cleanup pass failed: {error}"),
        }
    }

    info!(
        "local text rewrite completed (raw {} chars -> {} chars)",
        raw.chars().count(),
        finalized.chars().count()
    );
    Ok(finalized)
}

async fn rewrite_with_openai(
    raw: &str,
    mode: TextProcessingMode,
    ai_rewrite_skill: Option<&str>,
    openai_rewrite_model: &str,
    _local_model: LlmModelKind,
    emulate_enter: bool,
    protected_terms: &[String],
    http: &Client,
) -> Result<String, RewriteError> {
    let api_key = secrets::load_api_key().map_err(|_| OpenAiError::api_key_missing())?;
    let skill_body = if mode.requires_custom_skill() {
        Some(
            load_skill_body(ai_rewrite_skill)
                .map_err(|error| OpenAiError {
                    kind: crate::network::openai_error::OpenAiErrorKind::BadRequest,
                    status: None,
                    api_message: Some(error.to_string()),
                })?
                .filter(|value| !value.trim().is_empty())
                .ok_or(OpenAiError::custom_skill_missing())?,
        )
    } else {
        None
    };
    let config = rewrite_request_config(
        mode,
        skill_body.as_deref(),
        LlmModelKind::Qwen3_4B,
        emulate_enter,
        protected_terms,
    )?;
    let model = if openai_rewrite_model.trim().is_empty() {
        config.model
    } else {
        openai_rewrite_model.trim()
    };
    let user_message = if mode == TextProcessingMode::Optimization {
        format_optimization_user_message(raw)
    } else {
        format_rewrite_user_message(raw)
    };

    let first = request_rewrite(http, &api_key, &config, model, &user_message).await?;
    let first = sanitize_rewrite_output(&first);
    let mut result = first.clone();

    if is_ai_rewrite_mode(mode) && needs_mode_retry(mode, raw, &first) {
        warn!("AI rewrite off-contract, retrying with stronger prompt");
        let retry_config = RewriteRequestConfig {
            temperature: retry_temperature(mode),
            system_prompt: stronger_rewrite_prompt(mode, &config.system_prompt),
            model: config.model,
            use_gec_params: false,
        };
        let retry = request_rewrite(http, &api_key, &retry_config, model, &user_message).await?;
        let retry = sanitize_rewrite_output(&retry);
        if rewrite_improved_for_mode(mode, raw, &first, &retry) {
            info!(
                "AI rewrite retry applied (raw {} chars -> {} chars)",
                raw.chars().count(),
                retry.chars().count()
            );
            result = retry;
        } else if token_jaccard_similarity(raw, &retry) > token_jaccard_similarity(raw, &first) {
            result = retry;
        }
    }

    let finalized = finalize_mode_output(mode, raw, &result);
    info!(
        "text rewrite completed (raw {} chars -> {} chars)",
        raw.chars().count(),
        finalized.chars().count()
    );
    Ok(finalized)
}

async fn request_rewrite(
    http: &Client,
    api_key: &str,
    config: &RewriteRequestConfig,
    model: &str,
    user_message: &str,
) -> Result<String, RewriteError> {
    let retry = RetryConfig::default();
    let mut delay = retry.initial_delay_ms;

    for attempt in 0..retry.max_attempts {
        let omit_sampling = model_disallows_sampling_params(model);
        let request = ChatRequest {
            model,
            temperature: (!omit_sampling).then_some(config.temperature),
            top_p: (!omit_sampling).then_some(TOP_P),
            messages: vec![
                ChatMessage {
                    role: "system",
                    content: &config.system_prompt,
                },
                ChatMessage {
                    role: "user",
                    content: user_message,
                },
            ],
        };

        let response = http
            .post(OPENAI_CHAT_COMPLETIONS_URL)
            .bearer_auth(api_key)
            .json(&request)
            .send()
            .await;

        match response {
            Ok(response) => {
                if response.status().is_success() {
                    let payload: ChatResponse = response.json().await.map_err(|error| {
                        RewriteError::OpenAi(OpenAiError {
                            kind: crate::network::openai_error::OpenAiErrorKind::Network,
                            status: None,
                            api_message: Some(error.to_string()),
                        })
                    })?;

                    let text = payload
                        .choices
                        .first()
                        .and_then(|choice| choice.message.content.as_deref())
                        .map(str::trim)
                        .filter(|text| !text.is_empty())
                        .ok_or(RewriteError::OpenAi(OpenAiError::empty_response()))?
                        .to_string();

                    return Ok(text);
                }

                let status = response.status().as_u16();
                let body = response.text().await.unwrap_or_default();
                let parsed = OpenAiError::from_http(status, &body);
                if !parsed.retryable() || attempt + 1 >= retry.max_attempts {
                    return Err(RewriteError::OpenAi(parsed));
                }

                warn!(
                    "OpenAI rewrite attempt {} received retryable HTTP {status}: {}",
                    attempt + 1,
                    parsed.api_message.as_deref().unwrap_or("")
                );
            }
            Err(error) => {
                if attempt + 1 >= retry.max_attempts {
                    return Err(RewriteError::OpenAi(OpenAiError::from_network_exhausted(
                        &error,
                        retry.max_attempts,
                    )));
                }
            }
        }

        tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
        delay = (delay * 2).min(retry.max_delay_ms);
    }

    Err(RewriteError::OpenAi(OpenAiError {
        kind: crate::network::openai_error::OpenAiErrorKind::Network,
        status: None,
        api_message: Some(format!("failed after {} attempts", retry.max_attempts)),
    }))
}

fn format_rewrite_user_message(raw: &str) -> String {
    raw.trim().to_string()
}

fn local_optimization_completion_params(
    temperature: f32,
    input: &str,
    model: LlmModelKind,
) -> LlmCompletionParams {
    let mut params = LlmCompletionParams::for_optimization_rewrite(temperature);
    let estimated = input
        .chars()
        .count()
        .saturating_mul(2)
        .saturating_add(768);
    let cap = model.text_rewrite_max_output_tokens();
    params.max_tokens = (estimated as u32).clamp(256, cap);
    params
}

fn local_custom_skill_completion_params(
    temperature: f32,
    input: &str,
    model: LlmModelKind,
) -> LlmCompletionParams {
    let temperature = if model == LlmModelKind::Qwen25_7B {
        temperature.min(0.1)
    } else {
        temperature
    };
    let mut params = LlmCompletionParams::for_rewrite(temperature, model);
    let estimated = input
        .chars()
        .count()
        .saturating_mul(3)
        .saturating_add(512);
    let cap = model.text_rewrite_max_output_tokens();
    params.max_tokens = (estimated as u32).clamp(256, cap);
    params
}

async fn local_llm_complete(
    llm_engine: &LlmEngine,
    settings: &AppSettings,
    system_prompt: &str,
    user_message: &str,
    params: LlmCompletionParams,
) -> Result<String, RewriteError> {
    let model = settings.local_llm_model;
    let future = llm_engine.complete(system_prompt, user_message, params);
    let result = match model.text_rewrite_completion_timeout() {
        Some(timeout) => match tokio::time::timeout(timeout, future).await {
            Ok(inner) => inner,
            Err(_) => {
                warn!(
                    "local LLM rewrite timed out after {}s ({model:?})",
                    timeout.as_secs()
                );
                return Err(RewriteError::Local(user_error::localize_llm_error(
                    &format!(
                        "local LLM rewrite timed out after {} seconds",
                        timeout.as_secs()
                    ),
                    settings,
                )));
            }
        },
        None => future.await,
    };
    result.map_err(|error| {
        warn!("local LLM completion failed: {error}");
        RewriteError::Local(user_error::localize_llm_error(&error, settings))
    })
}

fn format_local_rewrite_user_message(
    raw: &str,
    mode: TextProcessingMode,
    model: LlmModelKind,
) -> String {
    if mode == TextProcessingMode::Optimization && model.prefer_compact_optimization_prompt() {
        raw.trim().to_string()
    } else if mode == TextProcessingMode::Optimization {
        format_optimization_user_message(raw)
    } else if mode == TextProcessingMode::CustomSkill {
        if model.prefer_plain_custom_skill_user_message() {
            raw.trim().to_string()
        } else {
            format!(
                "Transform the dictation below exactly as described in the system instructions. \
                 Reply with ONLY the transformed text (no reasoning, no tags).\n\n{}",
                raw.trim()
            )
        }
    } else {
        format_rewrite_user_message(raw)
    }
}

fn output_needs_local_tone_cleanup(input: &str, output: &str) -> bool {
    looks_like_raw_dictation(output) && token_jaccard_similarity(input, output) > 0.82
}

async fn local_profanity_cleanup_pass(
    text: &str,
    settings: &AppSettings,
    llm_engine: &LlmEngine,
    protected_terms: &[String],
) -> Result<String, RewriteError> {
    let system_prompt = local_llm_system_prompt(
        &local_profanity_cleanup_system_prompt(protected_terms),
        settings.local_llm_model,
    );
    let mut params =
        LlmCompletionParams::for_rewrite(OPTIMIZATION_RETRY_TEMPERATURE, settings.local_llm_model);
    params.max_tokens = (text.chars().count() as u32).saturating_mul(2).clamp(256, 1536);
    llm_engine
        .complete(&system_prompt, text.trim(), params)
        .await
        .map_err(|error| RewriteError::Local(user_error::localize_llm_error(&error, settings)))
        .map(|value| sanitize_rewrite_output(&value))
}

fn local_llm_system_prompt(base: &str, model: LlmModelKind) -> String {
    let mut prompt = if model.disable_thinking_for_text_rewrite() {
        format!("{base}\n/no_think")
    } else {
        base.to_string()
    };
    if model == LlmModelKind::GptOss20b {
        prompt.push_str(
            "\n\nReply on the final channel only. Output just the transformed text with no analysis or commentary.",
        );
    }
    prompt
}

fn strip_model_reasoning(text: &str) -> String {
    const TAG_PAIRS: [(&str, &str); 2] = [
        (concat!("<", "think", ">"), concat!("<", "/", "think", ">")),
        (
            concat!("<", "redacted_thinking", ">"),
            concat!("<", "/", "redacted_thinking", ">"),
        ),
    ];

    let mut cleaned = text.to_string();

    for (open, close) in TAG_PAIRS {
        while let Some(start) = cleaned.find(open) {
            if let Some(rel_end) = cleaned[start..].find(close) {
                let end = start + rel_end + close.len();
                cleaned.replace_range(start..end, "");
            } else {
                let before = cleaned[..start].trim();
                if !before.is_empty() {
                    cleaned = before.to_string();
                } else {
                    cleaned.truncate(start);
                }
                break;
            }
        }
    }

    let trimmed = cleaned.trim();
    if trimmed.is_empty() && !text.trim().is_empty() {
        recover_text_after_unclosed_reasoning(text)
    } else {
        trimmed.to_string()
    }
}

/// When the model stops mid-`think` block, keep any answer after a closed block or before the tag.
fn recover_text_after_unclosed_reasoning(text: &str) -> String {
    const THINK_CLOSE: &str = concat!("<", "/", "think", ">");
    const REDACTED_CLOSE: &str = concat!("<", "/", "redacted_thinking", ">");
    for close in [THINK_CLOSE, REDACTED_CLOSE] {
        if let Some(idx) = text.rfind(close) {
            let rest = text[idx + close.len()..].trim();
            if !rest.is_empty() {
                return rest.to_string();
            }
        }
    }
    String::new()
}

fn format_local_custom_skill_direct_user_message(skill: &str, raw: &str) -> String {
    format!("{}\n\n---\n\nDictation:\n{}", skill.trim(), raw.trim())
}

fn strip_llm_vocab_artifacts(text: &str) -> String {
    let mut out = text.to_string();
    const REMOVE_FRAGMENTS: &[&str] = &[
        "<|im_start|>",
        "",
        "<|im_start|>assistant",
        "<|im_start|>user",
        "<|im_start|>system",
        "<|endoftext|>",
        "<|end|>",
        "<|eot_id|>",
        "<unk>",
        "<UNK>",
        "{UNK]",
        "[UNK]",
        "▁",
        "<0x0A>",
    ];
    for fragment in REMOVE_FRAGMENTS {
        out = out.replace(fragment, "");
    }
    while out.contains("  ") {
        out = out.replace("  ", " ");
    }
    out.trim().to_string()
}

fn preprocess_raw_llm_output(raw: &str) -> String {
    let stripped = strip_model_reasoning(raw);
    if let Some(final_msg) = extract_harmony_final_message(&stripped) {
        return strip_llm_vocab_artifacts(&final_msg);
    }
    strip_llm_vocab_artifacts(&stripped)
}

/// GPT-OSS / Harmony-style templates: keep the `final` channel body only.
fn extract_harmony_final_message(text: &str) -> Option<String> {
    const FINAL_MARKER: &str = "<|channel|>final<|message|>";
    if let Some(start) = text.find(FINAL_MARKER) {
        let rest = text[start + FINAL_MARKER.len()..].trim_start();
        let end = rest.find("<|").unwrap_or(rest.len());
        let body = rest[..end].trim();
        if !body.is_empty() {
            return Some(body.to_string());
        }
    }
    None
}

fn fallback_from_raw_llm_output(raw: &str) -> String {
    let cleaned = preprocess_raw_llm_output(raw);
    let strict = extract_structured_rewrite_body(&cleaned);
    if !strict.trim().is_empty() {
        return strict;
    }
    sanitize_rewrite_output_lenient(raw)
}

fn pick_sanitized_rewrite_output(raw: &str) -> String {
    let preprocessed = preprocess_raw_llm_output(raw);
    let strict = sanitize_rewrite_output(&preprocessed);
    if !strict.trim().is_empty() {
        return strict;
    }
    let lenient = sanitize_rewrite_output_lenient(&preprocessed);
    if !lenient.trim().is_empty() {
        warn!("local LLM rewrite: using lenient sanitize (strict was empty)");
        return lenient;
    }
    let artifact_stripped = strip_llm_vocab_artifacts(raw);
    if !artifact_stripped.trim().is_empty() && artifact_stripped.trim() != raw.trim() {
        let recovered = sanitize_rewrite_output_lenient(&artifact_stripped);
        if !recovered.trim().is_empty() {
            warn!("local LLM rewrite: recovered text after stripping vocab artifacts");
            return recovered;
        }
    }
    String::new()
}

/// Keeps trailing text when the model stops mid-reasoning block; strips only *closed* think tags.
fn sanitize_rewrite_output_lenient(text: &str) -> String {
    const TAG_PAIRS: [(&str, &str); 2] = [
        (concat!("<", "think", ">"), concat!("<", "/", "think", ">")),
        (
            concat!("<", "redacted_thinking", ">"),
            concat!("<", "/", "redacted_thinking", ">"),
        ),
    ];
    let mut cleaned = text.to_string();
    for (open, close) in TAG_PAIRS {
        while let Some(start) = cleaned.find(open) {
            if let Some(rel_end) = cleaned[start..].find(close) {
                let end = start + rel_end + close.len();
                cleaned.replace_range(start..end, "");
            } else {
                break;
            }
        }
    }
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    extract_structured_rewrite_body(trimmed)
}

fn sanitize_rewrite_output(text: &str) -> String {
    let mut cleaned = strip_model_reasoning(text);

    if (cleaned.starts_with('"') && cleaned.ends_with('"'))
        || (cleaned.starts_with('«') && cleaned.ends_with('»'))
    {
        cleaned = cleaned
            .trim_matches(|c| c == '"' || c == '«' || c == '»')
            .trim()
            .to_string();
    }

    for prefix in [
        "Исправленный текст:",
        "Отредактированный текст:",
        "Выход:",
        "Corrected:",
        "Edited:",
    ] {
        if cleaned
            .to_ascii_lowercase()
            .starts_with(&prefix.to_ascii_lowercase())
        {
            cleaned = cleaned[prefix.len()..].trim().to_string();
            break;
        }
    }

    extract_structured_rewrite_body(&cleaned)
}

fn extract_structured_rewrite_body(text: &str) -> String {
    let markers = [
        "### Отредактированный текст",
        "### Cleaned-up text",
        "### Cleaned up text",
        "### Очищенный текст",
    ];

    for marker in markers {
        let Some(start) = text.find(marker) else {
            continue;
        };
        let mut body = text[start + marker.len()..].trim_start();
        if let Some(stripped) = body.strip_prefix(':') {
            body = stripped.trim_start();
        }
        let end = body
            .find("\n### ")
            .or_else(|| body.find("\n## "))
            .unwrap_or(body.len());
        let extracted = body[..end].trim();
        if !extracted.is_empty() {
            return ensure_spaces_after_punctuation(&dedupe_near_duplicate_passages(extracted));
        }
    }

    let text = ensure_spaces_after_punctuation(&dedupe_near_duplicate_passages(text));
    crate::text::basic_cleanup::collapse_orphan_dot_artifacts(&text)
}

fn output_has_massive_repetition(input: &str, output: &str) -> bool {
    let output = output.trim();
    if output.len() < 160 {
        return false;
    }

    let words: Vec<_> = output.split_whitespace().collect();
    if words.len() >= 24 {
        let mid = words.len() / 2;
        let first = words[..mid].join(" ");
        let second = words[mid..].join(" ");
        if token_jaccard_similarity(&first, &second) >= 0.85 {
            return true;
        }
    }

    let deduped = dedupe_near_duplicate_passages(output);
    deduped.len() + 48 < output.len() && token_jaccard_similarity(input, output) > 0.55
}

fn is_ai_rewrite_mode(mode: TextProcessingMode) -> bool {
    matches!(
        mode,
        TextProcessingMode::Optimization | TextProcessingMode::CustomSkill
    )
}

fn retry_temperature(mode: TextProcessingMode) -> f32 {
    match mode {
        TextProcessingMode::Optimization => OPTIMIZATION_RETRY_TEMPERATURE,
        TextProcessingMode::CustomSkill => CUSTOM_SKILL_RETRY_TEMPERATURE,
        TextProcessingMode::Original | TextProcessingMode::Basic => OPTIMIZATION_RETRY_TEMPERATURE,
    }
}

fn stronger_rewrite_prompt(mode: TextProcessingMode, base_prompt: &str) -> String {
    match mode {
        TextProcessingMode::Optimization => format!(
            "{base_prompt}\n\n{STRONGER_OPTIMIZATION_SUFFIX}\n\n{STRONGER_ELEVATION_SUFFIX}"
        ),
        TextProcessingMode::CustomSkill => format!(
            "{base_prompt}\n\n{STRONGER_CUSTOM_SKILL_SUFFIX}\n\n{STRONGER_ELEVATION_SUFFIX}"
        ),
        TextProcessingMode::Original | TextProcessingMode::Basic => base_prompt.to_string(),
    }
}

fn needs_mode_retry(mode: TextProcessingMode, input: &str, output: &str) -> bool {
    match mode {
        TextProcessingMode::Optimization => needs_optimization_retry(input, output),
        TextProcessingMode::CustomSkill => needs_custom_skill_retry(input, output),
        TextProcessingMode::Original | TextProcessingMode::Basic => false,
    }
}

/// Custom skills (e.g. translation): do not retry when output already changed script or meaning.
fn needs_custom_skill_retry(input: &str, output: &str) -> bool {
    if output.trim().is_empty() {
        return true;
    }
    if custom_skill_transform_applied(input, output) {
        return false;
    }
    needs_stronger_rewrite(input, output)
}

fn custom_skill_transform_applied(input: &str, output: &str) -> bool {
    let input = input.trim();
    let output = output.trim();
    if input.is_empty() || output.is_empty() {
        return false;
    }
    if cross_script_transform(input, output) {
        return true;
    }
    token_jaccard_similarity(input, output) < 0.55
}

fn cross_script_transform(input: &str, output: &str) -> bool {
    let in_cyr = cyrillic_letter_ratio(input);
    let out_cyr = cyrillic_letter_ratio(output);
    let in_lat = latin_letter_ratio(input);
    let out_lat = latin_letter_ratio(output);
    if in_cyr > 0.25 && out_lat > 0.45 && out_cyr < 0.15 {
        return true;
    }
    if in_lat > 0.45 && out_cyr > 0.25 && out_lat < 0.15 {
        return true;
    }
    false
}

fn cyrillic_letter_ratio(text: &str) -> f64 {
    let mut letters = 0u32;
    let mut cyr = 0u32;
    for ch in text.chars() {
        if ch.is_alphabetic() {
            letters += 1;
            if ('\u{0400}'..='\u{04FF}').contains(&ch) {
                cyr += 1;
            }
        }
    }
    if letters == 0 {
        0.0
    } else {
        cyr as f64 / letters as f64
    }
}

fn latin_letter_ratio(text: &str) -> f64 {
    let mut letters = 0u32;
    let mut lat = 0u32;
    for ch in text.chars() {
        if ch.is_alphabetic() {
            letters += 1;
            if ch.is_ascii_alphabetic() {
                lat += 1;
            }
        }
    }
    if letters == 0 {
        0.0
    } else {
        lat as f64 / letters as f64
    }
}

fn needs_stronger_rewrite(input: &str, output: &str) -> bool {
    if contains_profanity(input) && contains_profanity(output) {
        return true;
    }

    if contains_profanity(input) && token_jaccard_similarity(input, output) > 0.65 {
        return true;
    }

    let similarity = token_jaccard_similarity(input, output);
    if similarity > SIMILARITY_RETRY_THRESHOLD {
        return true;
    }

    looks_like_raw_dictation(input) && similarity > 0.72
}

/// Optimization-only: retry when output is too raw, not expanded, or answers instead of editing.
fn needs_optimization_retry(input: &str, output: &str) -> bool {
    if optimization_answered_instead_of_editing(input, output) {
        return true;
    }

    let input_trim = input.trim();
    let output_trim = output.trim();
    if input_trim.is_empty() || output_trim.is_empty() {
        return false;
    }

    if optimization_is_verbatim_polish(input_trim, output_trim) {
        return false;
    }

    if contains_profanity(input_trim) && contains_profanity(output_trim) {
        return true;
    }

    if contains_profanity(input_trim)
        && token_jaccard_similarity(input_trim, output_trim) > 0.65
    {
        return true;
    }

    let similarity = token_jaccard_similarity(input_trim, output_trim);
    let input_words = input_trim.split_whitespace().count();
    let output_words = output_trim.split_whitespace().count();

    if similarity >= SIMILARITY_RETRY_THRESHOLD {
        return true;
    }

    if input_words >= 3 && output_words <= input_words {
        return true;
    }

    if looks_like_raw_dictation(input_trim) && similarity > 0.72 {
        return true;
    }

    output_has_massive_repetition(input_trim, output_trim)
}

fn finalize_mode_output(mode: TextProcessingMode, raw: &str, output: &str) -> String {
    if mode == TextProcessingMode::Optimization
        && optimization_answered_instead_of_editing(raw, output)
    {
        warn!("optimization output looks like an answer, using dictation fallback");
        apply_optimization_dictation_fallback(raw)
    } else if mode == TextProcessingMode::Optimization {
        apply_optimization_paragraphs(&ensure_spaces_after_punctuation(output))
    } else {
        ensure_spaces_after_punctuation(output)
    }
}

fn apply_optimization_dictation_fallback(raw: &str) -> String {
    let mut text = apply_basic_cleanup(raw);
    if text.is_empty() {
        return text;
    }

    if optimization_input_looks_like_question(raw) && !text.ends_with('?') {
        text.push('?');
    }

    text
}

fn optimization_is_verbatim_polish(input: &str, output: &str) -> bool {
    fn letters_only_lower(text: &str) -> String {
        text.to_lowercase()
            .chars()
            .filter(|ch| ch.is_alphanumeric())
            .collect()
    }

    letters_only_lower(input) == letters_only_lower(output)
}

fn optimization_input_looks_like_question(text: &str) -> bool {
    let lower = text.to_lowercase();
    if text.contains('?') {
        return true;
    }

    [
        "сколько",
        "какой",
        "какая",
        "какие",
        "как ",
        "когда",
        "где",
        "почему",
        "зачем",
        "кто",
        "what ",
        "how ",
        "when ",
        "where ",
        "why ",
        "who ",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
}

const RU_NUMBER_WORDS: &[(&str, u8)] = &[
    ("ноль", 0),
    ("один", 1),
    ("одна", 1),
    ("одно", 1),
    ("два", 2),
    ("две", 2),
    ("три", 3),
    ("четыре", 4),
    ("пять", 5),
    ("шесть", 6),
    ("семь", 7),
    ("восемь", 8),
    ("девять", 9),
    ("десять", 10),
];

const OPTIMIZATION_CLARIFICATION_MARKERS: &[&str] = &[
    "позволь уточнить",
    "позвольте уточнить",
    "имели в виду",
    "имел в виду",
    "или что-то другое",
    "уточните",
    "could you clarify",
    "did you mean",
    "let me clarify",
    "just to clarify",
];

const OPTIMIZATION_ASSISTANT_OPENERS: &[&str] = &[
    "я могу ",
    "я умею ",
    "конечно",
    "разумеется",
    "столица ",
    "i can ",
    "sure,",
    "certainly",
];

fn token_to_number(token: &str) -> Option<u8> {
    if token.chars().all(|ch| ch.is_ascii_digit()) {
        return token.parse().ok();
    }

    RU_NUMBER_WORDS
        .iter()
        .find_map(|(word, value)| (*word == token).then_some(*value))
}

fn extract_number_sequence(text: &str) -> Vec<u8> {
    let lower = text.to_lowercase();
    let mut nums = Vec::new();

    for part in lower.split(|ch: char| ch.is_whitespace() || matches!(ch, ',' | ';' | '/')) {
        let token = part
            .trim()
            .trim_matches(|ch: char| !ch.is_alphanumeric());
        if token.is_empty() {
            continue;
        }
        if let Some(value) = token_to_number(token) {
            nums.push(value);
        }
    }

    nums
}

fn optimization_input_is_number_sequence(text: &str) -> bool {
    let nums = extract_number_sequence(text);
    if nums.len() < 2 {
        return false;
    }

    let token_count = text
        .split(|ch: char| ch.is_whitespace() || matches!(ch, ',' | ';' | '/'))
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .count();

    nums.len() * 2 >= token_count
}

fn output_distorts_input_numbers(input: &str, output: &str) -> bool {
    if !optimization_input_is_number_sequence(input) {
        return false;
    }

    let input_nums = extract_number_sequence(input);
    let output_nums = extract_number_sequence(output);
    if output_nums.is_empty() {
        return false;
    }

    input_nums != output_nums
}

fn optimization_output_is_clarification_response(output: &str) -> bool {
    let lower = output.to_lowercase();
    OPTIMIZATION_CLARIFICATION_MARKERS
        .iter()
        .any(|marker| lower.contains(marker))
}

/// Enforces the Optimization prompt contract — not used for Custom Skill.
fn optimization_answered_instead_of_editing(input: &str, output: &str) -> bool {
    let input_trim = input.trim();
    let output_trim = output.trim();
    if input_trim.is_empty() || output_trim.is_empty() {
        return false;
    }

    if optimization_output_is_clarification_response(output_trim) {
        return true;
    }

    if output_distorts_input_numbers(input_trim, output_trim) {
        return true;
    }

    let input_l = input_trim.to_lowercase();
    let output_l = output_trim.to_lowercase();

    let input_has_equals = input_trim.contains('=');
    let output_has_equals = output_trim.contains('=');
    let input_has_ravno = input_l.contains("равно");
    let output_has_ravno = output_l.contains("равно");

    if (output_has_equals || output_has_ravno) && !input_has_equals && !input_has_ravno {
        return true;
    }

    if optimization_input_looks_like_question(input_trim)
        && (output_has_equals || output_has_ravno)
        && !output_l.contains('?')
    {
        return true;
    }

    let similarity = token_jaccard_similarity(input_trim, output_trim);
    let input_words = input_trim.split_whitespace().count();
    let output_words = output_trim.split_whitespace().count();

    if input_words >= 3 && similarity < 0.45 && output_words >= input_words {
        let lower = output_l;
        if OPTIMIZATION_ASSISTANT_OPENERS
            .iter()
            .any(|marker| lower.starts_with(marker))
        {
            return true;
        }
    }

    if optimization_input_is_number_sequence(input_trim)
        && output_trim.ends_with('?')
        && !input_trim.contains('?')
    {
        return true;
    }

    false
}

fn rewrite_improved_for_mode(
    mode: TextProcessingMode,
    input: &str,
    first: &str,
    retry: &str,
) -> bool {
    if rewrite_improved(input, first, retry) {
        return true;
    }

    if mode == TextProcessingMode::Optimization
        && needs_optimization_retry(input, first)
        && !needs_optimization_retry(input, retry)
    {
        return true;
    }

    if mode == TextProcessingMode::Optimization && needs_optimization_retry(input, first) {
        return token_jaccard_similarity(input, retry) > token_jaccard_similarity(input, first);
    }

    false
}

fn rewrite_improved(input: &str, first: &str, retry: &str) -> bool {
    if retry.trim().is_empty() {
        return false;
    }

    if retry.eq_ignore_ascii_case(first) {
        return false;
    }

    token_jaccard_similarity(input, retry) < token_jaccard_similarity(input, first)
}

fn looks_like_raw_dictation(text: &str) -> bool {
    let lower = text.to_lowercase();
    const FILLERS: &[&str] = &[
        " и так далее",
        " так далее",
        " в общем",
        " всякие",
        " там ",
        " ну ",
        " как бы",
        " типа",
        " короче",
        " значит",
        " в частности",
        " слова паразит",
        " слова-паразит",
        " всякие там",
    ];

    if FILLERS.iter().any(|marker| lower.contains(marker)) {
        return true;
    }

    let words = text.split_whitespace().count();
    let sentence_marks = text
        .chars()
        .filter(|ch| matches!(ch, '.' | '!' | '?'))
        .count();

    words > 12 && sentence_marks <= 1
}

fn token_jaccard_similarity(left: &str, right: &str) -> f64 {
    let left_tokens = normalized_tokens(left);
    let right_tokens = normalized_tokens(right);

    if left_tokens.is_empty() && right_tokens.is_empty() {
        return 1.0;
    }

    let left_set: HashSet<_> = left_tokens.iter().collect();
    let right_set: HashSet<_> = right_tokens.iter().collect();
    let intersection = left_set.intersection(&right_set).count();
    let union = left_set.union(&right_set).count();

    if union == 0 {
        1.0
    } else {
        intersection as f64 / union as f64
    }
}

fn normalized_tokens(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split_whitespace()
        .map(|token| {
            token
                .trim_matches(|ch: char| !ch.is_alphanumeric() && ch != '-')
                .to_string()
        })
        .filter(|token| !token.is_empty())
        .collect()
}

fn rewrite_request_config(
    mode: TextProcessingMode,
    skill_body: Option<&str>,
    local_model: LlmModelKind,
    emulate_enter: bool,
    protected_terms: &[String],
) -> Result<RewriteRequestConfig, RewriteError> {
    match mode {
        TextProcessingMode::Optimization => {
            let use_gec = local_model.is_gec();
            let mut system_prompt = if use_gec {
                gec_system_prompt()
            } else {
                optimization_system_prompt_for_local_model(
                    local_model,
                    emulate_enter,
                    protected_terms,
                )
            };
            if use_gec {
                system_prompt.push_str(&format_protected_terms_section(protected_terms));
            }
            Ok(RewriteRequestConfig {
                model: AI_REWRITE_MODEL,
                temperature: if use_gec {
                    0.0
                } else {
                    OPTIMIZATION_TEMPERATURE
                },
                system_prompt,
                use_gec_params: use_gec,
            })
        }
        TextProcessingMode::CustomSkill => {
            let skill_body = skill_body
                .filter(|value| !value.trim().is_empty())
                .ok_or(OpenAiError::custom_skill_missing())?;
            Ok(RewriteRequestConfig {
                model: AI_REWRITE_MODEL,
                temperature: if local_model.is_gec() {
                    0.0
                } else {
                    CUSTOM_SKILL_TEMPERATURE
                },
                system_prompt: skill_body.trim().to_string(),
                use_gec_params: local_model.is_gec(),
            })
        }
        TextProcessingMode::Original | TextProcessingMode::Basic => {
            panic!("rewrite_request_config must not be called for non-AI mode: {mode:?}")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::optimization_prompt::optimization_system_prompt;

    #[test]
    fn sampling_params_omitted_for_reasoning_and_gpt5_models() {
        assert!(model_disallows_sampling_params("gpt-5.4-mini"));
        assert!(model_disallows_sampling_params("gpt-5"));
        assert!(model_disallows_sampling_params("o4-mini"));
        assert!(!model_disallows_sampling_params("gpt-4.1-mini"));
        assert!(!model_disallows_sampling_params("gpt-4o"));
    }

    #[test]
    fn optimization_uses_dedicated_prompt_and_model() {
        let config = rewrite_request_config(
            TextProcessingMode::Optimization,
            None,
            LlmModelKind::Qwen3_4B,
            false,
            &[],
        )
        .unwrap();
        assert_eq!(config.model, AI_REWRITE_MODEL);
        assert_eq!(config.temperature, OPTIMIZATION_TEMPERATURE);
        assert!(config.system_prompt.contains("литературный редактор"));
        assert!(config.system_prompt.contains("ПРИОРИТЕТ 1"));

        let full = rewrite_request_config(
            TextProcessingMode::Optimization,
            None,
            LlmModelKind::Qwen25_7B,
            false,
            &[],
        )
        .unwrap();
        assert!(full.system_prompt.contains("ИЕРАРХИЯ ПРАВИЛ"));
    }

    #[test]
    fn optimization_prompt_skips_newline_commands_when_emulate_enter() {
        let config = rewrite_request_config(
            TextProcessingMode::Optimization,
            None,
            LlmModelKind::Qwen3_4B,
            true,
            &[],
        )
        .unwrap();
        assert!(config.system_prompt.contains("новая строка"));
        assert!(!config
            .system_prompt
            .contains("«новая строка» / «абзац» → перевод строки"));
    }

    #[test]
    fn custom_skill_uses_skill_body_as_full_prompt() {
        let config = rewrite_request_config(
            TextProcessingMode::CustomSkill,
            Some("Custom prompt instructions"),
            LlmModelKind::Qwen3_4B,
            false,
            &[],
        )
        .unwrap();
        assert_eq!(config.model, AI_REWRITE_MODEL);
        assert_eq!(config.temperature, CUSTOM_SKILL_TEMPERATURE);
        assert_eq!(config.system_prompt, "Custom prompt instructions");
    }

    #[test]
    fn custom_skill_requires_body() {
        assert!(rewrite_request_config(
            TextProcessingMode::CustomSkill,
            None,
            LlmModelKind::Qwen3_4B,
            false,
            &[],
        )
        .is_err());
    }

    #[test]
    fn gec_model_uses_gec_prompt_for_optimization() {
        let config = rewrite_request_config(
            TextProcessingMode::Optimization,
            None,
            LlmModelKind::Gec08B,
            false,
            &["AcmeSuite".to_string()],
        )
        .unwrap();
        assert!(config.use_gec_params);
        assert_eq!(config.temperature, 0.0);
        assert!(config.system_prompt.contains("корректор"));
        assert!(config.system_prompt.contains("AcmeSuite"));
    }

    #[test]
    fn detects_raw_dictation_with_fillers() {
        let raw = "задача моделей всех и режимов чтобы исключить слова паразиты и в общем всякие там дублирование так далее";
        assert!(looks_like_raw_dictation(raw));
    }

    #[test]
    fn requests_stronger_rewrite_when_output_too_close() {
        let raw = "задача моделей всех и режимов чтобы исключить слова паразиты и в общем всякие там дублирование так далее";
        assert!(needs_stronger_rewrite(raw, raw));
    }

    #[test]
    fn requests_stronger_rewrite_for_clean_dictation_left_unchanged() {
        let raw = "в любом случае я использую облачное решение потому что у меня включена не базовая чистка а оптимизация";
        assert!(needs_stronger_rewrite(raw, raw));
    }

    #[test]
    fn sanitize_strips_wrapping_quotes_and_prefix() {
        assert_eq!(
            sanitize_rewrite_output("«Исправленный текст: привет мир»"),
            "привет мир"
        );
    }

    #[test]
    fn sanitize_extracts_structured_optimization_body() {
        let raw = "### Отредактированный текст\nПервый абзац.\n\n### Неясные или повреждённые места\n—\n";
        assert_eq!(sanitize_rewrite_output(raw), "Первый абзац.");
    }

    #[test]
    fn sanitize_strips_thinking_blocks() {
        const THINK_OPEN: &str = concat!("<", "think", ">");
        const THINK_CLOSE: &str = concat!("<", "/", "think", ">");
        let raw = format!(
            "{THINK_OPEN}long reasoning{THINK_CLOSE}Раз, два, три, четыре, пять."
        );
        assert_eq!(
            sanitize_rewrite_output(&raw),
            "Раз, два, три, четыре, пять."
        );
    }

    #[test]
    fn sanitize_drops_incomplete_thinking_block() {
        const THINK_OPEN: &str = concat!("<", "think", ">");
        let raw = format!("{THINK_OPEN}still reasoning without closing tag");
        assert_eq!(sanitize_rewrite_output(&raw), "");
    }

    #[test]
    fn rewrite_improved_prefers_less_similar_retry() {
        let raw = "ну в общем задача исключить слова паразиты и так далее";
        let first = "ну в общем задача исключить слова паразиты и так далее";
        let retry = "Задача — исключить слова-паразиты.";
        assert!(rewrite_improved(raw, first, retry));
    }

    #[test]
    fn requests_stronger_rewrite_when_profanity_survives() {
        let raw = "это же пиздец какой-то";
        assert!(needs_stronger_rewrite(raw, raw));
        assert!(needs_stronger_rewrite(
            raw,
            "это же пиздец какой-то, если честно",
        ));
    }

    #[test]
    fn optimization_retry_when_model_answers_math_question() {
        let raw = "сколько будет два плюс два";
        let answer = "Два плюс два равно четыре.";
        assert!(needs_optimization_retry(raw, answer));
        assert!(!needs_optimization_retry(
            raw,
            "Сколько будет два плюс два?"
        ));
    }

    #[test]
    fn optimization_detects_word_math_answer() {
        let raw = "три плюс четыре сколько";
        let answer = "3 + 4 равно 7.";
        assert!(optimization_answered_instead_of_editing(raw, answer));
        assert_eq!(
            finalize_mode_output(TextProcessingMode::Optimization, raw, answer),
            "Три плюс четыре сколько?"
        );
    }

    #[test]
    fn custom_skill_does_not_use_optimization_retry_heuristics() {
        let raw = "сколько будет два плюс два";
        let answer = "Два плюс два равно четыре.";
        assert!(!needs_mode_retry(TextProcessingMode::CustomSkill, raw, answer));
        assert_eq!(
            finalize_mode_output(TextProcessingMode::CustomSkill, raw, answer),
            answer
        );
    }

    #[test]
    fn custom_skill_accepts_english_translation_without_retry() {
        let raw = "привет это тестовая диктовка для перевода";
        let en = "Hello this is a test dictation for translation";
        assert!(custom_skill_transform_applied(raw, en));
        assert!(!needs_custom_skill_retry(raw, en));
        assert!(needs_custom_skill_retry(raw, raw));
    }

    #[test]
    fn strip_llm_vocab_artifacts_removes_unk_and_chat_tokens() {
        let raw = "<|im_start|>assistant\nHello {UNK] world[UNK]";
        assert_eq!(
            strip_llm_vocab_artifacts(raw),
            "Hello world"
        );
    }

    #[test]
    fn pick_sanitized_recovers_after_unk_stripping() {
        let raw = "This is fine English.{UNK]";
        let out = pick_sanitized_rewrite_output(raw);
        assert_eq!(out, "This is fine English.");
    }

    #[test]
    fn extract_harmony_final_channel_body() {
        let raw = "<|channel|>analysis<|message|>thinking...<|channel|>final<|message|>Hello world<|end|>";
        assert_eq!(
            extract_harmony_final_message(raw).as_deref(),
            Some("Hello world")
        );
    }

    #[test]
    fn optimization_detects_clarification_on_number_sequence() {
        let raw = "1,2,3,4,5";
        let answer =
            "Позвольте уточнить: вы имели в виду последовательность чисел от двух до девяти или что-то другое?";
        assert!(optimization_answered_instead_of_editing(raw, answer));
        assert!(needs_optimization_retry(raw, answer));
        assert_eq!(
            finalize_mode_output(TextProcessingMode::Optimization, raw, answer),
            "1, 2, 3, 4, 5"
        );
    }

    #[test]
    fn optimization_accepts_formatted_number_sequence() {
        let raw = "один два три четыре пять";
        let edited = "Один, два, три, четыре, пять.";
        assert!(!optimization_answered_instead_of_editing(raw, edited));
        assert_eq!(
            finalize_mode_output(TextProcessingMode::Optimization, raw, edited),
            edited
        );
    }

    #[test]
    fn optimization_prompt_preserves_number_lists() {
        let prompt = optimization_system_prompt(false, &[]);
        assert!(prompt.contains("Числа, списки, код и команды"));
        assert!(prompt.contains("1,2,3,4,5"));
        assert!(prompt.contains("Позвольте уточнить"));
    }

}
