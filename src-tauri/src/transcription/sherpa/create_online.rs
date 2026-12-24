use std::sync::Mutex;

use sherpa_onnx::{OnlineRecognizer, OnlineRecognizerConfig};

static CREATE_LOCK: Mutex<()> = Mutex::new(());

/// Sherpa native init is not safe concurrently; serialize create across streaming + batch paths.
pub fn create_online_recognizer(config: &OnlineRecognizerConfig) -> Option<OnlineRecognizer> {
    let _guard = CREATE_LOCK.lock().ok()?;
    OnlineRecognizer::create(config)
}
