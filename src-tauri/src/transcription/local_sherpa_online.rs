//! Batch transcription via sherpa **online** streaming models (whole-file decode).

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use tokio_util::sync::CancellationToken;

use crate::audio::resampler::TARGET_SAMPLE_RATE;
use crate::audio::segment::AudioSegment;
use crate::settings::AppSettings;
use crate::transcription::local_stt_model_store::bundle_ready_for_settings;
use crate::transcription::models::{TranscriptionOptions, TranscriptionResult};
use crate::transcription::provider::{TranscriptionError, TranscriptionProvider};
use crate::text::normalize::strip_stt_special_tokens;
use crate::transcription::sherpa::{build_online_config, create_online_recognizer};

pub struct LocalSherpaOnlineProvider {
    settings: Arc<Mutex<AppSettings>>,
    bundle_dir: PathBuf,
    _cancel: CancellationToken,
}

impl LocalSherpaOnlineProvider {
    pub fn new_with_bundle(
        settings: AppSettings,
        bundle_dir: PathBuf,
        cancel: CancellationToken,
    ) -> Self {
        Self {
            settings: Arc::new(Mutex::new(settings)),
            bundle_dir,
            _cancel: cancel,
        }
    }

    fn decode_whole(
        &self,
        audio: &AudioSegment,
        _options: &TranscriptionOptions,
    ) -> Result<String, TranscriptionError> {
        let settings = self
            .settings
            .lock()
            .map_err(|_| TranscriptionError::InferenceFailed("settings lock poisoned".into()))?;
        if !bundle_ready_for_settings(&settings, settings.local_stt_variant()) {
            return Err(TranscriptionError::ModelNotFound(
                self.bundle_dir.display().to_string(),
            ));
        }
        if audio.sample_rate != TARGET_SAMPLE_RATE {
            return Err(TranscriptionError::InvalidAudio(format!(
                "expected {} Hz, got {}",
                TARGET_SAMPLE_RATE,
                audio.sample_rate
            )));
        }

        let config = build_online_config(&settings, &self.bundle_dir)
            .map_err(TranscriptionError::InferenceFailed)?;
        let recognizer = create_online_recognizer(&config).ok_or_else(|| {
            TranscriptionError::InferenceFailed("failed to create sherpa online recognizer".into())
        })?;
        let stream = recognizer.create_stream();
        stream.accept_waveform(audio.sample_rate as i32, &audio.samples);
        stream.input_finished();

        while recognizer.is_ready(&stream) {
            recognizer.decode(&stream);
        }

        let text = recognizer
            .get_result(&stream)
            .map(|r| strip_stt_special_tokens(r.text.trim()))
            .unwrap_or_default();
        Ok(text)
    }
}

#[async_trait]
impl TranscriptionProvider for LocalSherpaOnlineProvider {
    async fn transcribe(
        &self,
        audio: AudioSegment,
        options: TranscriptionOptions,
    ) -> Result<TranscriptionResult, TranscriptionError> {
        if self._cancel.is_cancelled() {
            return Err(TranscriptionError::Cancelled);
        }
        let text = self.decode_whole(&audio, &options)?;
        Ok(TranscriptionResult {
            text,
            confidence: None,
            whisper_segments: None,
            timed_segments: None,
            audio_peak: None,
            audio_rms: None,
            detected_language: None,
        })
    }
}
