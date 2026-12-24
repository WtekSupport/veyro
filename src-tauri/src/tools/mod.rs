pub mod audio_to_srt;

pub mod audio_to_srt_timing;

pub mod dictation_session_audio;
pub mod dictation_transcripts;

pub mod docx_export;

pub mod heavy_job;

pub mod shared;

pub mod speech_analysis;

pub mod voice_file;

pub mod voice_watch;

pub mod mcp_voice_console;

#[cfg(feature = "local-separation")]

pub mod vocal_separator;



pub use audio_to_srt::{

    subtitle_stt_capability, transcribe_audio_to_srt, AudioToSrtOptions, AudioToSrtResult,

    SubtitleSttCapability,

};

pub use voice_file::{

    transcribe_voice_file, VoiceFileOptions, VoiceFileTranscriptionResult,

};

pub use speech_analysis::{

    analyze_speech_analysis_file, create_speech_analysis_speaker_profile, export_markdown,
    list_speech_analysis_models, list_speech_analysis_speaker_profiles,
    list_speech_analysis_tongue_twisters, pick_export_path,
    speech_analysis_ensure_models, speech_analysis_load_disk_cache, speech_analysis_resolve_plan,
    SpeakerProfileSummary, SpeechAnalysisOptions, SpeechAnalysisPlan, SpeechAnalysisReport,
    TongueTwisterPreset,
    SpeechModelStatusDto,

};



#[cfg(feature = "local-separation")]

pub use vocal_separator::{

    separate_vocal_file, split_instrumental_further, SplitInstrumentalResult,

    VocalSeparatorInvokeOptions, VocalSeparatorResult,

};



#[cfg(not(feature = "local-separation"))]

mod vocal_separator_stub {

    use serde::{Deserialize, Serialize};



    #[derive(Debug, Clone, Default, Deserialize, specta::Type)]

    #[serde(rename_all = "camelCase")]

    #[allow(dead_code)]

    pub struct VocalSeparatorInvokeOptions {

        #[serde(default)]

        pub profile: Option<crate::settings::VocalSeparatorProfile>,

        #[serde(default)]

        pub output_format: Option<crate::settings::VocalSeparatorOutputFormat>,

        #[serde(default)]

        pub output_dir: Option<String>,

        #[serde(default)]

        pub normalize: Option<bool>,

    }



    #[derive(Debug, Serialize, specta::Type)]

    #[serde(rename_all = "camelCase")]

    pub struct VocalSeparatorResult {

        pub file_name: String,

        pub vocals_path: String,

        pub instrumental_path: String,

        #[serde(default)]

        pub warnings: Vec<String>,

    }



    #[derive(Debug, Serialize, specta::Type)]

    #[serde(rename_all = "camelCase")]

    pub struct InstrumentStemResult {

        pub name: String,

        pub path: String,

    }



    #[derive(Debug, Serialize, specta::Type)]

    #[serde(rename_all = "camelCase")]

    pub struct SplitInstrumentalResult {

        pub file_name: String,

        pub stems: Vec<InstrumentStemResult>,

        #[serde(default)]

        pub warnings: Vec<String>,

    }



    pub async fn split_instrumental_further(

        _app: tauri::AppHandle,

        _ctx: std::sync::Arc<crate::app::context::AppContext>,

        _path: String,

        _options: VocalSeparatorInvokeOptions,

    ) -> Result<SplitInstrumentalResult, String> {

        Err("tools.vocalSeparator.unavailable".to_string())

    }

}



#[cfg(not(feature = "local-separation"))]

pub use vocal_separator_stub::{

    split_instrumental_further, SplitInstrumentalResult, VocalSeparatorInvokeOptions,

    VocalSeparatorResult,

};


