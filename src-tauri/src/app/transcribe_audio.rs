use std::sync::Arc;
use std::time::Duration;

use crate::transcription::models::WhisperProgressCallback;

use tracing::warn;

use crate::audio::preprocess::{preprocess_segment, PreprocessOptions};
use crate::audio::segment::AudioSegment;
use crate::settings::AppSettings;
use crate::transcription::prompt::{build_whisper_prompt, WhisperPromptInput};
use crate::transcription::{
    whisper_transcription_language, TranscriptionError, TranscriptionOptions,
    TranscriptionProvider, TranscriptionResult, WhisperDecodingOptions,
};

const RETRY_MIN_DURATION_MS: u64 = 400;
/// whisper.cpp rejects decode below ~1 s; pad rather than returning empty text.
const MIN_DECODE_DURATION_MS: u64 = 1000;

fn pad_for_decode(segment: AudioSegment) -> AudioSegment {
    segment.pad_to_min_duration_ms(MIN_DECODE_DURATION_MS)
}

/// Wall-clock budget for one VAD segment decode (scales with audio length).
pub fn transcribe_timeout_for_segment(duration_ms: u64) -> Duration {
    let ms = duration_ms.saturating_mul(8).clamp(15_000, 300_000);
    Duration::from_millis(ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pad_for_decode_meets_whisper_minimum() {
        let short = AudioSegment::new(vec![0.0; 11_200], 16_000, 1);
        assert_eq!(short.duration_ms, 700);
        let padded = pad_for_decode(short);
        assert!(padded.duration_ms >= MIN_DECODE_DURATION_MS);
    }

    #[test]
    fn transcribe_timeout_scales_with_audio() {
        assert_eq!(
            transcribe_timeout_for_segment(500),
            Duration::from_millis(15_000)
        );
        assert_eq!(
            transcribe_timeout_for_segment(10_000),
            Duration::from_millis(80_000)
        );
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct TranscribeSegmentFlags {
    pub request_segment_timestamps: bool,
    pub request_word_timestamps: bool,
}

pub async fn transcribe_segment_with_retries(
    transcriber: Arc<dyn TranscriptionProvider>,
    segment: AudioSegment,
    captured: AudioSegment,
    settings: &AppSettings,
    prompt_input: WhisperPromptInput<'_>,
    whisper_progress: Option<WhisperProgressCallback>,
    flags: TranscribeSegmentFlags,
    auto_language_hint: Option<String>,
) -> Result<TranscriptionResult, TranscriptionError> {
    let segment = pad_for_decode(segment);
    let captured = pad_for_decode(captured);

    let prompt = build_whisper_prompt(&prompt_input);
    let options = TranscriptionOptions {
        language: whisper_transcription_language(settings),
        auto_language_hint,
        prompt: prompt.clone(),
        model: settings.transcription_model.clone(),
        whisper_decoding: Some(WhisperDecodingOptions::default()),
        dictionary_path: crate::settings::resolve_dictionary_file_path(settings)
            .ok()
            .map(|path| path.display().to_string()),
        whisper_progress: whisper_progress.clone(),
        request_segment_timestamps: flags.request_segment_timestamps,
        request_word_timestamps: flags.request_word_timestamps,
    };

    let mut transcription = transcriber
        .transcribe(segment.clone(), options.clone())
        .await;

    if matches!(transcription.as_ref(), Ok(result) if result.text.is_empty())
        && captured.duration_ms >= RETRY_MIN_DURATION_MS
    {
        let normalize_only = preprocess_segment(
            captured.clone(),
            PreprocessOptions {
                enabled: true,
                noise_reduction_enabled: false,
                normalize_only: true,
            },
        );
        if !normalize_only.skipped_as_silence {
            warn!(
                duration_ms = captured.duration_ms,
                "retrying transcription with normalize-only preprocess"
            );
            transcription = transcriber
                .transcribe(normalize_only.segment, options.clone())
                .await;
        }
    }

    if matches!(transcription.as_ref(), Ok(result) if result.text.is_empty())
        && captured.duration_ms >= RETRY_MIN_DURATION_MS
    {
        warn!(
            duration_ms = captured.duration_ms,
            "retrying transcription on raw capture audio"
        );
        let permissive = TranscriptionOptions {
            whisper_decoding: Some(WhisperDecodingOptions::permissive()),
            prompt: None,
            whisper_progress: whisper_progress.clone(),
            request_segment_timestamps: flags.request_segment_timestamps,
            request_word_timestamps: flags.request_word_timestamps,
            ..options
        };
        transcription = transcriber
            .transcribe(captured.clone(), permissive)
            .await;
    }

    transcription
}
