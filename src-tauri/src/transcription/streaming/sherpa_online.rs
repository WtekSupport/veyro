use std::sync::Mutex;

use sherpa_onnx::{OnlineRecognizer, OnlineStream};

use crate::audio::resampler::TARGET_SAMPLE_RATE;
use crate::settings::LocalSttStreamingBackend;
use crate::transcription::local_stt_model_store::bundle_ready_for_settings;
use crate::transcription::sherpa::{build_online_config, create_online_recognizer};
use crate::text::normalize::strip_stt_special_tokens;
use crate::transcription::streaming::backend::{StreamingSttBackend, StreamingSttStartOptions};
use crate::transcription::streaming::StreamingSttEvent;

fn sanitize_online_hypothesis(raw: &str) -> String {
    strip_stt_special_tokens(raw.trim())
}

pub struct SherpaOnlineStreamingBackend {
    recognizer: Mutex<Option<OnlineRecognizer>>,
    stream: Mutex<Option<OnlineStream>>,
    last_partial: Mutex<String>,
    utterance_id: Mutex<u32>,
}

impl SherpaOnlineStreamingBackend {
    pub fn new() -> Self {
        Self {
            recognizer: Mutex::new(None),
            stream: Mutex::new(None),
            last_partial: Mutex::new(String::new()),
            utterance_id: Mutex::new(0),
        }
    }

    fn decode_available(&self) -> Vec<StreamingSttEvent> {
        let mut out = Vec::new();
        let Ok(rec_guard) = self.recognizer.lock() else {
            return out;
        };
        let Some(recognizer) = rec_guard.as_ref() else {
            return out;
        };
        let Ok(mut stream_guard) = self.stream.lock() else {
            return out;
        };
        let Some(stream) = stream_guard.as_mut() else {
            return out;
        };

        while recognizer.is_ready(stream) {
            recognizer.decode(stream);
            let mut closed_utterance = false;
            if let Some(result) = recognizer.get_result(stream) {
                let text = sanitize_online_hypothesis(&result.text);
                if result.is_final {
                    if !text.is_empty() {
                        let utterance_id = self
                            .utterance_id
                            .lock()
                            .map(|g| *g)
                            .unwrap_or(0);
                        out.push(StreamingSttEvent::Final {
                            text: text.clone(),
                            utterance_id,
                        });
                        if let Ok(mut id) = self.utterance_id.lock() {
                            *id = id.saturating_add(1);
                        }
                        if let Ok(mut last) = self.last_partial.lock() {
                            last.clear();
                        }
                    }
                    recognizer.reset(stream);
                    closed_utterance = true;
                } else if !text.is_empty() {
                    let changed = self
                        .last_partial
                        .lock()
                        .map(|mut last| {
                            if *last != text {
                                *last = text.clone();
                                true
                            } else {
                                false
                            }
                        })
                        .unwrap_or(false);
                    if changed {
                        let utterance_id = self
                            .utterance_id
                            .lock()
                            .map(|g| *g)
                            .unwrap_or(0);
                        out.push(StreamingSttEvent::Partial {
                            text,
                            utterance_id,
                        });
                    }
                }
            }
            if !closed_utterance && recognizer.is_endpoint(stream) {
                if let Some(result) = recognizer.get_result(stream) {
                    let text = sanitize_online_hypothesis(&result.text);
                    if !text.is_empty() {
                        let utterance_id = self
                            .utterance_id
                            .lock()
                            .map(|g| *g)
                            .unwrap_or(0);
                        out.push(StreamingSttEvent::Final {
                            text,
                            utterance_id,
                        });
                        if let Ok(mut id) = self.utterance_id.lock() {
                            *id = id.saturating_add(1);
                        }
                    }
                }
                recognizer.reset(stream);
                if let Ok(mut last) = self.last_partial.lock() {
                    last.clear();
                }
            }
        }
        out
    }
}

impl StreamingSttBackend for SherpaOnlineStreamingBackend {
    fn start(&mut self, opts: StreamingSttStartOptions) -> Result<(), String> {
        self.stop()?;
        let settings = &opts.settings;
        let variant = settings.local_stt_variant();
        if crate::settings::variant_spec(variant).streaming_backend != LocalSttStreamingBackend::SherpaOnline
        {
            return Err("not a sherpa online streaming variant".into());
        }
        if !bundle_ready_for_settings(settings, variant) {
            return Err("sherpa streaming bundle is not ready".into());
        }
        let config = build_online_config(settings, std::path::Path::new("."))?;
        let recognizer = create_online_recognizer(&config)
            .ok_or_else(|| "failed to create sherpa online recognizer".to_string())?;
        let stream = recognizer.create_stream();
        *self
            .recognizer
            .lock()
            .map_err(|_| "sherpa lock poisoned".to_string())? = Some(recognizer);
        *self
            .stream
            .lock()
            .map_err(|_| "sherpa lock poisoned".to_string())? = Some(stream);
        if let Ok(mut id) = self.utterance_id.lock() {
            *id = 0;
        }
        if let Ok(mut last) = self.last_partial.lock() {
            last.clear();
        }
        let _ = opts.final_silence_ms;
        Ok(())
    }

    fn push_pcm_f32(&mut self, sample_rate: u32, samples: &[f32]) -> Result<(), String> {
        if sample_rate != TARGET_SAMPLE_RATE {
            return Err(format!(
                "sherpa online expects {TARGET_SAMPLE_RATE} Hz, got {sample_rate}"
            ));
        }
        let stream = self
            .stream
            .lock()
            .map_err(|_| "sherpa lock poisoned".to_string())?;
        let Some(stream) = stream.as_ref() else {
            return Err("sherpa online stream not started".into());
        };
        stream.accept_waveform(sample_rate as i32, samples);
        Ok(())
    }

    fn poll_events(&mut self) -> Vec<StreamingSttEvent> {
        self.decode_available()
    }

    fn flush_utterance(&mut self) -> Result<(), String> {
        if let Ok(stream_guard) = self.stream.lock() {
            if let Some(stream) = stream_guard.as_ref() {
                stream.input_finished();
            }
        }
        Ok(())
    }

    fn stop(&mut self) -> Result<(), String> {
        if let Ok(mut stream) = self.stream.lock() {
            *stream = None;
        }
        if let Ok(mut rec) = self.recognizer.lock() {
            *rec = None;
        }
        if let Ok(mut last) = self.last_partial.lock() {
            last.clear();
        }
        Ok(())
    }
}
