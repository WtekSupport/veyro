mod config;
#[cfg(feature = "local-sherpa-stt")]
mod config_online;
#[cfg(feature = "local-sherpa-stt")]
mod create_online;

pub use crate::transcription::offline_decode::{
    clip_audio_for_offline_decode, max_offline_audio_ms, merge_transcript_pieces,
    NEMO_ENCODER_CHUNK_OVERLAP_MS, NEMO_ENCODER_MAX_AUDIO_MS,
};
pub use config::{build_offline_config, execution_provider};
#[cfg(feature = "local-sherpa-stt")]
pub use config_online::build_online_config;
#[cfg(feature = "local-sherpa-stt")]
pub use create_online::create_online_recognizer;
