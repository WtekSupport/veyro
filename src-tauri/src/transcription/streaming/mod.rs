mod backend;
mod crispasr;
#[cfg(feature = "local-sherpa-stt")]
mod sherpa_online;

pub use backend::{
    create_streaming_backend, streaming_backend_for_settings, StreamingSttBackend,
    StreamingSttStartOptions,
};
pub use crispasr::parse_crispasr_jsonl_line;

#[derive(Debug, Clone)]
pub enum StreamingSttEvent {
    Partial {
        text: String,
        utterance_id: u32,
    },
    Final {
        text: String,
        utterance_id: u32,
    },
    Error(String),
}
