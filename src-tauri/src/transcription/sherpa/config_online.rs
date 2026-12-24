use std::path::Path;

use sherpa_onnx::{OnlineRecognizerConfig, OnlineTransducerModelConfig};

use crate::settings::{AppSettings, SherpaOnnxLayout};
use crate::transcription::local_stt_model_store::{
    effective_sherpa_bundle_dir, matching_sherpa_files,
};

use super::execution_provider;

pub fn build_online_config(
    settings: &AppSettings,
    _bundle_dir: &Path,
) -> Result<OnlineRecognizerConfig, String> {
    let variant = settings.local_stt_variant();
    let bundle_dir = effective_sherpa_bundle_dir(settings, variant).map_err(|e| e.to_string())?;
    let layout = crate::settings::variant_spec(variant)
        .sherpa_layout
        .ok_or_else(|| "not a sherpa STT variant".to_string())?;

    matching_sherpa_files(variant, &bundle_dir).ok_or_else(|| {
        format!(
            "incomplete sherpa online bundle at {}",
            bundle_dir.display()
        )
    })?;

    let mut config = OnlineRecognizerConfig::default();
    config.feat_config.sample_rate = 16000;
    config.feat_config.feature_dim = 80;
    config.model_config.num_threads = settings.local_sherpa_num_threads.clamp(1, 16) as i32;
    config.model_config.provider = Some(execution_provider(settings).to_string());
    config.model_config.debug = false;
    config.enable_endpoint = true;
    match layout {
        SherpaOnnxLayout::StreamingZipformerEn2023 => {
            config.decoding_method = Some("greedy_search".into());
            config.model_config.transducer = OnlineTransducerModelConfig {
                encoder: Some(path_string(
                    &bundle_dir,
                    "encoder-epoch-99-avg-1.int8.onnx",
                )?),
                decoder: Some(path_string(&bundle_dir, "decoder-epoch-99-avg-1.onnx")?),
                joiner: Some(path_string(
                    &bundle_dir,
                    "joiner-epoch-99-avg-1.int8.onnx",
                )?),
            };
            config.model_config.tokens = Some(path_string(&bundle_dir, "tokens.txt")?);
            config.model_config.model_type = Some("zipformer".into());
        }
        SherpaOnnxLayout::StreamingZipformerRu2024 => {
            config.decoding_method = Some("greedy_search".into());
            let files = matching_sherpa_files(variant, &bundle_dir)
                .ok_or_else(|| "missing sherpa streaming RU vosk files".to_string())?;
            config.model_config.transducer = OnlineTransducerModelConfig {
                encoder: Some(path_string(&bundle_dir, files[0])?),
                decoder: Some(path_string(&bundle_dir, files[1])?),
                joiner: Some(path_string(&bundle_dir, files[2])?),
            };
            config.model_config.tokens = Some(path_string(&bundle_dir, files[3])?);
            config.model_config.model_type = Some("zipformer2".into());
        }
        _ => {
            return Err(format!(
                "variant {:?} is not a sherpa online streaming layout",
                variant
            ));
        }
    }

    Ok(config)
}

fn path_string(base: &Path, relative: &str) -> Result<String, String> {
    let path = base.join(relative);
    if !path.is_file() {
        return Err(format!("missing sherpa online file: {}", path.display()));
    }
    let display = path.display().to_string();
    path.into_os_string()
        .into_string()
        .map_err(|_| format!("non-utf8 path: {display}"))
}
