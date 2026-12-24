use serde::Serialize;

use crate::settings::vocal_separator::VocalSeparatorProfile;

#[derive(Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SeparationModelStatus {
    pub profile: VocalSeparatorProfile,
    pub path: String,
    pub exists: bool,
    pub download_size_mb: u32,
    pub ram_mb: u32,
    pub vram_mb: Option<u32>,
    pub selected: bool,
    pub hf_model_page_url: String,
}
