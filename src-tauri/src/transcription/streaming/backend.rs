use crate::settings::{AppSettings, LocalSttStreamingBackend, LocalSttVariant};
use crate::settings::{variant_spec, LocalSttEngine};

use super::StreamingSttEvent;

pub struct StreamingSttStartOptions {
    pub settings: AppSettings,
    pub final_silence_ms: u32,
}

pub trait StreamingSttBackend: Send {
    fn start(&mut self, opts: StreamingSttStartOptions) -> Result<(), String>;
    fn push_pcm_f32(&mut self, sample_rate: u32, samples: &[f32]) -> Result<(), String>;
    fn poll_events(&mut self) -> Vec<StreamingSttEvent>;
    fn flush_utterance(&mut self) -> Result<(), String>;
    fn stop(&mut self) -> Result<(), String>;
}

pub fn create_streaming_backend(variant: LocalSttVariant) -> Result<Box<dyn StreamingSttBackend>, String> {
    let spec = variant_spec(variant);
    match spec.streaming_backend {
        LocalSttStreamingBackend::CrispAsrJsonl => {
            Ok(Box::new(super::crispasr::CrispAsrStreamingBackend::new()))
        }
        LocalSttStreamingBackend::SherpaOnline => {
            #[cfg(feature = "local-sherpa-stt")]
            {
                Ok(Box::new(super::sherpa_online::SherpaOnlineStreamingBackend::new()))
            }
            #[cfg(not(feature = "local-sherpa-stt"))]
            {
                let _ = spec;
                Err("sherpa online streaming is not compiled in this build".into())
            }
        }
        LocalSttStreamingBackend::BatchOnly => Err(format!(
            "variant {:?} ({:?}) does not support native streaming",
            variant, spec.engine
        )),
    }
}

pub fn streaming_backend_for_settings(settings: &AppSettings) -> Result<Box<dyn StreamingSttBackend>, String> {
    let variant = settings.local_stt_variant();
    if variant_spec(variant).engine == LocalSttEngine::Sidecar
        && variant_spec(variant).streaming_backend == LocalSttStreamingBackend::CrispAsrJsonl
    {
        return create_streaming_backend(variant);
    }
    create_streaming_backend(variant)
}
