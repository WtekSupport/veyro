import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { commands } from "./generated/bindings";

export { commands } from "./generated/bindings";

export type AppState =
  | "initializing"
  | "disabled"
  | "ready"
  | "listening"
  | "processing"
  | "transcribing"
  | "injecting"
  | "error"
  | "permission_required"
  | "microphone_unavailable"
  | "network_unavailable";

export type InjectionMode = "paste" | "keyboard" | "auto";
export type UiLocale = "en" | "ru";
export type UiMode = "expert" | "homemaker";
export type VadThresholdMode = "auto" | "manual";
export type VadEngine = "silero" | "webrtc";
export type HomemakerDataStorage = "cloud" | "local";
export type TextProcessingMode =
  | "original"
  | "basic"
  | "optimization"
  | "custom_skill";

export type WhisperModelKind =
  | "base"
  | "small"
  | "medium"
  | "large_v3_turbo"
  | "large_v3";

export type SherpaSttModelKind =
  | "parakeet_tdt_0_6b_v3"
  | "qwen3_asr_0_6b"
  | "qwen3_asr_1_7b"
  | "giga_am_v3_e2e_rnnt"
  | "giga_am_v3_e2e_ctc"
  | "sherpa_streaming_zipformer_en"
  | "sherpa_streaming_zipformer_ru";

export type SidecarSttModelKind = "canary_qwen_2_5b" | "granite_speech_3_3_8b";

export type LocalSttModelKind = WhisperModelKind | SherpaSttModelKind | SidecarSttModelKind;

export type LocalSttEngine = "whisper" | "sherpa" | "sidecar";

export type LocalSttFamily =
  | "whisper_base"
  | "whisper_small"
  | "whisper_medium"
  | "whisper_large_v3_turbo"
  | "whisper_large_v3"
  | "parakeet_tdt_0_6b_v3"
  | "qwen3_asr_0_6b"
  | "qwen3_asr_1_7b"
  | "giga_am_v3_e2e_rnnt"
  | "giga_am_v3_e2e_ctc"
  | "canary_qwen_2_5b"
  | "granite_speech_3_3_8b"
  | "sherpa_streaming_zipformer_en"
  | "sherpa_streaming_zipformer_ru";

export type LocalSttQuant =
  | "legacy"
  | "q4_0"
  | "q5"
  | "q8_0"
  | "int8"
  | "fp16"
  | "fp32";
export type TextRewriteProvider = "openai" | "local";
export type LlmModelKind =
  | "qwen3_4b"
  | "t_lite_it21"
  | "qwen25_7b"
  | "gec08b"
  | "qwen36_35b_a3b"
  | "gpt_oss_20b"
  | "gemma4_12b";

export interface StatusSnapshot {
  state: AppState;
  enabled: boolean;
  push_to_talk: boolean;
  ptt_hold: boolean;
  hotkey: string;
  microphone_device: string | null;
  language: string | null;
  injection_mode: InjectionMode;
  last_error: string | null;
  injection_available: boolean;
  injection_backend: string;
}

export type CaptureSourceKind = "microphone" | "microphone_and_loopback" | "app_loopback";

export interface LoopbackAppInfo {
  processId: number;
  name: string;
  peak: number;
}

export interface LoopbackAppsResponse {
  supported: boolean;
  apps: LoopbackAppInfo[];
}

export interface AppSettings {
  enabled: boolean;
  global_hotkey: string;
  push_to_talk: boolean;
  ptt_hold: boolean;
  recording_indicator: boolean;
  abort_on_focus_loss: boolean;
  /** @deprecated use recording_indicator */
  live_dictation_field_indicator?: boolean;
  hotkey_game_mode: boolean;
  hotkey_block_system: boolean;
  microphone_device: string | null;
  capture_source?: CaptureSourceKind;
  loopback_app_pid?: number | null;
  loopback_app_name?: string | null;
  language: string | null;
  transcription_provider: string;
  transcription_model: string;
  local_whisper_models_dir: string | null;
  local_stt_model: LocalSttModelKind;
  local_stt_family: LocalSttFamily;
  local_stt_quant: LocalSttQuant;
  local_whisper_use_gpu: boolean;
  local_whisper_beam_size: number;
  local_sherpa_num_threads?: number;
  streaming_stt_enabled?: boolean;
  text_rewrite_provider: TextRewriteProvider;
  openai_rewrite_model?: string;
  local_llm_model: LlmModelKind;
  local_llm_models_dir: string | null;
  local_llm_use_gpu: boolean;
  local_llm_n_cpu_moe: number;
  ai_rewrite_skill: string | null;
  whisper_prompt_prefix: string;
  data_storage_dir: string | null;
  transcription_dictionary_path: string | null;
  audio_preprocess_enabled: boolean;
  audio_noise_reduction_enabled: boolean;
  vad_pre_speech_buffer_ms: number;
  vad_minimum_speech_ms: number;
  vad_maximum_segment_ms: number;
  injection_mode: InjectionMode;
  spoken_punctuation: boolean;
  silero_te: boolean;
  text_processing_mode: TextProcessingMode;
  numbers_as_words: boolean;
  soft_line_breaks: boolean;
  emulate_enter: boolean;
  enter_trigger_phrase: string;
  start_on_boot: boolean;
  check_updates_on_startup: boolean;
  capslock_ptt: boolean;
  show_notifications: boolean;
  log_level: string;
  silence_timeout_ms: number;
  vad_engine: VadEngine;
  vad_threshold_mode: VadThresholdMode;
  vad_voice_threshold_percent: number;
  vad_auto_threshold_percent: number;
  ui_locale: UiLocale;
  ui_mode: UiMode;
  /** 0 = never unload local STT on idle */
  stt_idle_unload_sec: number;
  /** 0 = never unload local LLM on idle */
  llm_idle_unload_sec: number;
  prewarm_local_models_at_startup: boolean;
  weak_pc_mode: boolean;
  weak_pc_spill_to_disk: boolean;
  weak_pc_ram_segment_cap: number;
  weak_pc_max_disk_queue_mb: number;
  weak_pc_reduce_prewarm: boolean;
  vocal_separator_profile?: "quality" | "fast" | "legacy";
  vocal_separator_output_format?: "wav" | "flac" | "match_source";
  vocal_separator_output_dir?: string | null;
  vocal_separator_normalize?: boolean;
  voice_watch?: VoiceWatchSettings;
}

export type VoiceWatchNotifyMode = "off" | "result" | "result_and_copy";

export interface VoiceWatchSettings {
  enabled: boolean;
  folders: string[];
  recursive: boolean;
  extensions: string[];
  stable_ms: number;
  max_size_mb: number;
  max_duration_min: number;
  name_filter: string;
  only_local_providers: boolean;
  text_mode_override: string;
  notify: VoiceWatchNotifyMode;
  delete_source_after: boolean;
  move_source_after: boolean;
  history_retention_days: number;
}

export function defaultVoiceWatchSettings(): VoiceWatchSettings {
  return {
    enabled: false,
    folders: [],
    recursive: false,
    extensions: ["ogg", "oga", "opus"],
    stable_ms: 1500,
    max_size_mb: 50,
    max_duration_min: 30,
    name_filter: "",
    only_local_providers: true,
    text_mode_override: "inherit",
    notify: "result",
    delete_source_after: false,
    move_source_after: false,
    history_retention_days: 30,
  };
}

export interface SettingsPatch {
  enabled?: boolean;
  global_hotkey?: string;
  push_to_talk?: boolean;
  ptt_hold?: boolean;
  recording_indicator?: boolean;
  abort_on_focus_loss?: boolean;
  live_dictation_field_indicator?: boolean;
  hotkey_game_mode?: boolean;
  hotkey_block_system?: boolean;
  microphone_device?: string | null;
  capture_source?: CaptureSourceKind;
  loopback_app_pid?: number | null;
  loopback_app_name?: string | null;
  language?: string | null;
  transcription_provider?: string;
  transcription_model?: string;
  local_whisper_models_dir?: string | null;
  local_stt_model?: LocalSttModelKind;
  local_stt_family?: LocalSttFamily;
  local_stt_quant?: LocalSttQuant;
  local_whisper_model?: LocalSttModelKind;
  local_whisper_use_gpu?: boolean;
  local_whisper_beam_size?: number;
  local_sherpa_num_threads?: number;
  text_rewrite_provider?: TextRewriteProvider;
  openai_rewrite_model?: string;
  local_llm_model?: LlmModelKind;
  local_llm_models_dir?: string | null;
  local_llm_use_gpu?: boolean;
  local_llm_n_cpu_moe?: number;
  ai_rewrite_skill?: string | null;
  whisper_prompt_prefix?: string;
  data_storage_dir?: string | null;
  transcription_dictionary_path?: string | null;
  audio_preprocess_enabled?: boolean;
  audio_noise_reduction_enabled?: boolean;
  vad_pre_speech_buffer_ms?: number;
  vad_minimum_speech_ms?: number;
  vad_maximum_segment_ms?: number;
  injection_mode?: InjectionMode;
  spoken_punctuation?: boolean;
  silero_te?: boolean;
  text_processing_mode?: TextProcessingMode;
  numbers_as_words?: boolean;
  soft_line_breaks?: boolean;
  emulate_enter?: boolean;
  enter_trigger_phrase?: string;
  start_on_boot?: boolean;
  check_updates_on_startup?: boolean;
  capslock_ptt?: boolean;
  show_notifications?: boolean;
  log_level?: string;
  silence_timeout_ms?: number;
  vad_engine?: VadEngine;
  vad_threshold_mode?: VadThresholdMode;
  vad_voice_threshold_percent?: number;
  vad_auto_threshold_percent?: number;
  ui_locale?: UiLocale;
  ui_mode?: UiMode;
  homemaker_data_storage?: HomemakerDataStorage;
  apply_homemaker_local_setup?: boolean;
  stt_idle_unload_sec?: number;
  llm_idle_unload_sec?: number;
  prewarm_local_models_at_startup?: boolean;
  weak_pc_mode?: boolean;
  weak_pc_spill_to_disk?: boolean;
  weak_pc_ram_segment_cap?: number;
  weak_pc_max_disk_queue_mb?: number;
  weak_pc_reduce_prewarm?: boolean;
  vocal_separator_profile?: "quality" | "fast" | "legacy";
  vocal_separator_output_format?: "wav" | "flac" | "match_source";
  vocal_separator_output_dir?: string | null;
  vocal_separator_normalize?: boolean;
  voice_watch?: VoiceWatchSettings;
}

export interface HomemakerLocalSetup {
  local_stt_model: LocalSttModelKind;
  local_stt_family: LocalSttFamily;
  local_stt_quant: LocalSttQuant;
  local_llm_model: LlmModelKind;
  local_whisper_use_gpu: boolean;
  local_llm_use_gpu: boolean;
  whisper_download_needed: boolean;
  llm_download_needed: boolean;
  whisper_size_mb: number;
  llm_size_mb: number;
}

export interface DiagnosticsSnapshot {
  state: AppState;
  audio_running: boolean;
  audio_capturing: boolean;
  push_to_talk: boolean;
  hotkey: string;
  injection_available: boolean;
  injection_backend: string;
  has_api_key: boolean;
  microphone_device: string | null;
  pending_segments: number;
  callbacks_enabled: boolean;
  whisper_backend: string;
  whisper_local_compiled: boolean;
  whisper_gpu_compiled: boolean;
  sherpa_gpu_compiled?: boolean;
  local_stt_gpu_compiled?: boolean;
  capslock_ptt_supported: boolean;
  hotkey_game_mode_supported: boolean;
  hotkey_backend: string;
  hook_active: boolean;
  text_processing_mode: string;
  transcription_provider: string;
  text_rewrite_provider: string;
  local_llm_model: string;
  local_llm_compiled: boolean;
  local_llm_gpu_compiled: boolean;
  local_llm_ready: boolean;
  whisper_loaded: boolean;
  local_stt_loaded: boolean;
  local_stt_engine: string;
  local_stt_model: string;
  sherpa_stt_compiled: boolean;
  vad_engine: string;
  vad_silero_compiled: boolean;
  vad_silero_runtime_ok: boolean;
  silero_te_compiled?: boolean;
  llm_loaded: boolean;
  settings_webview_alive: boolean;
  about_webview_alive: boolean;
  process_elevated: boolean;
  hotkeys_blocked_by_elevation: boolean;
  show_notifications: boolean;
  system_notifications_available: boolean;
}

export interface ActivityLogEntry {
  timestamp_ms: number;
  level: "info" | "warn" | "error";
  message_key: string;
  message_args?: Record<string, unknown>;
}

export interface ErrorPayload {
  code: string;
  message: string;
}

export interface TranscriptionCompletedPayload {
  char_count: number;
}

export const EVENTS = {
  stateChanged: "app://state-changed",
  listeningStarted: "app://listening-started",
  listeningStopped: "app://listening-stopped",
  overlayListening: "app://overlay-listening",
  sttHypothesis: "app://stt-hypothesis",
  transcriptionStarted: "app://transcription-started",
  transcriptionCompleted: "app://transcription-completed",
  injectionCompleted: "app://injection-completed",
  error: "app://error",
  microphoneChanged: "app://microphone-changed",
  activityLog: "app://activity-log",
  whisperModelDownloadProgress: "app://whisper-model-download-progress",
  llmModelDownloadProgress: "app://llm-model-download-progress",
  sileroTeDownloadProgress: "app://silero-te-download-progress",
  sileroVadDownloadProgress: "app://silero-vad-download-progress",
  skillImported: "app://skill-imported",
  skillImportFlow: "app://skill-import-flow",
  skillsChanged: "app://skills-changed",
  settingsChanged: "app://settings-changed",
  appStats: "app-stats",
  voiceFileProgress: "app://voice-file-progress",
  voiceFilesWindowReady: "app://voice-files-window-ready",
  dictationTranscriptUpdated: "app://dictation-transcript-updated",
  dictationTranscriptsWindowReady: "app://dictation-transcripts-window-ready",
  voiceQueueChanged: "app://voice-queue-changed",
  voiceHistoryChanged: "app://voice-history-changed",
  voiceHistoryOpen: "app://voice-history-open",
  audioSrtProgress: "app://audio-srt-progress",
  audioSrtWindowReady: "app://audio-srt-window-ready",
  vocalSeparatorProgress: "app://vocal-separator-progress",
  vocalSeparatorWindowReady: "app://vocal-separator-window-ready",
  separationModelDownloadProgress: "app://separation-model-download-progress",
  diarizationModelDownloadProgress: "app://diarization-model-download-progress",
  speechAnalysisProgress: "app://speech-analysis-progress",
  speechAnalysisWindowReady: "app://speech-analysis-window-ready",
  mcpVoiceConsoleWindowReady: "app://mcp-voice-console-window-ready",
  mcpServerStatusChanged: "app://mcp-server-status-changed",
} as const;

export type VoiceFileProgressPhase =
  | "decoding"
  | "transcribing"
  | "text_cleanup"
  | "ai_rewrite"
  | "done";

export interface VoiceFileProgressPayload {
  path: string;
  phase: VoiceFileProgressPhase;
  /** 0–100 within the current phase, when the backend reports it */
  percent?: number;
}

export interface AppStats {
  cpu_percent: number;
  memory_mb: number;
  process_count: number;
}

export async function setResourceStatsEnabled(enabled: boolean): Promise<void> {
  await invoke<void>("set_resource_stats_enabled", { enabled });
}

export async function getAppStats(): Promise<AppStats> {
  return invoke<AppStats>("get_app_stats");
}

export interface WhisperModelDownloadProgress {
  downloaded: number;
  total: number | null;
  percent: number | null;
}

export interface SileroTeModelStatus {
  path: string;
  exists: boolean;
  size_mb: number;
  runtime_ready: boolean;
  assets_ready: boolean;
  runtime_path: string;
}

export interface SileroVadModelStatus {
  path: string;
  exists: boolean;
  size_mb: number;
}

export type SileroModelDownloadProgress = WhisperModelDownloadProgress;

export interface LocalSttModelInfo {
  family: LocalSttFamily;
  quant: LocalSttQuant;
  variant_id: string;
  engine: LocalSttEngine;
  path: string;
  exists: boolean;
  size_mb: number;
  selected: boolean;
}

export interface LocalSttFamilyInfo {
  family: LocalSttFamily;
  engine: LocalSttEngine;
  quants: LocalSttQuant[];
  name_i18n_key: string;
  plate_i18n_key: string;
}

export interface LocalSttVariantInfo {
  family: LocalSttFamily;
  quant: LocalSttQuant;
  variant_id: string;
  engine: LocalSttEngine;
  available: boolean;
  download_size_mb: number;
  disk_bytes: number | null;
  path: string;
  exists: boolean;
  ram_mb: number;
  vram_mb: number | null;
  speed_tier: number;
  accuracy_tier: number;
  features_i18n_key: string;
  supports_native_streaming: boolean;
}

export interface LocalSttStreamingCapabilitySnapshot {
  enabled: boolean;
  variantSupportsStreaming: boolean;
  sessionActive: boolean;
}

export interface WhisperModelInfo {
  kind: WhisperModelKind;
  path: string;
  exists: boolean;
  size_mb: number;
  selected: boolean;
}

export interface AiSkillInfo {
  filename: string;
  name: string;
  description: string;
}

export async function getStatus(): Promise<StatusSnapshot> {
  return invoke<StatusSnapshot>("get_status");
}

export async function recoverEngine(): Promise<StatusSnapshot> {
  return invoke<StatusSnapshot>("recover_engine");
}

export async function getSettings(): Promise<AppSettings> {
  return invoke<AppSettings>("get_settings");
}

export async function updateSettings(
  patch: SettingsPatch,
): Promise<AppSettings> {
  return invoke<AppSettings>("update_settings", { patch });
}

export async function getHomemakerLocalSetup(): Promise<HomemakerLocalSetup> {
  return invoke<HomemakerLocalSetup>("get_homemaker_local_setup");
}

export async function getHomemakerHotkeyPresets(): Promise<string[]> {
  return invoke<string[]>("get_homemaker_hotkey_presets");
}

export async function getDevices(): Promise<string[]> {
  return invoke<string[]>("get_devices");
}

export async function getLoopbackApps(): Promise<LoopbackAppsResponse> {
  return invoke<LoopbackAppsResponse>("get_loopback_apps");
}

export async function prewarmMicrophone(deviceId: string | null): Promise<void> {
  return invoke<void>("prewarm_microphone", { deviceId });
}

export async function forceUnloadLocalModels(): Promise<void> {
  await invoke("force_unload_local_models");
}

export async function prewarmLocalModels(): Promise<void> {
  return invoke<void>("prewarm_local_models");
}

export async function setApiKey(key: string): Promise<void> {
  return invoke<void>("set_api_key", { key });
}

export async function clearApiKey(): Promise<void> {
  return invoke<void>("clear_api_key_command");
}

export async function hasApiKey(): Promise<boolean> {
  return invoke<boolean>("has_api_key_command");
}

export async function getDiagnostics(): Promise<DiagnosticsSnapshot> {
  return invoke<DiagnosticsSnapshot>("get_diagnostics");
}

export async function ensureMicMonitor(): Promise<void> {
  await invoke("ensure_mic_monitor");
}

export async function getMicLevel(): Promise<number> {
  return invoke<number>("get_mic_level");
}

export interface MicMonitorSnapshot {
  level_percent: number;
  speech_active: boolean;
  /** Capture/VAD consuming mic (continuous capturing, or PTT gate open). */
  vad_active: boolean;
  effective_threshold_percent: number;
  history: number[];
}

export async function getMicMonitorSnapshot(): Promise<MicMonitorSnapshot> {
  return invoke<MicMonitorSnapshot>("get_mic_monitor_snapshot");
}

export async function calibrateVadThreshold(): Promise<number> {
  return invoke<number>("calibrate_vad_threshold");
}

export async function getActivityLog(): Promise<ActivityLogEntry[]> {
  return invoke<ActivityLogEntry[]>("get_activity_log");
}

export async function clearActivityLog(): Promise<void> {
  return invoke<void>("clear_activity_log");
}

export interface WhisperModelStatus {
  path: string;
  exists: boolean;
}

export async function getWhisperModelStatus(): Promise<WhisperModelStatus> {
  return invoke<WhisperModelStatus>("get_whisper_model_status");
}

export interface TranscriptionLanguageInfo {
  code: string;
  name: string;
}

export async function listTranscriptionLanguages(): Promise<TranscriptionLanguageInfo[]> {
  return invoke<TranscriptionLanguageInfo[]>("list_transcription_languages");
}

export async function listWhisperModels(): Promise<WhisperModelInfo[]> {
  return invoke<WhisperModelInfo[]>("list_whisper_models");
}

export async function listLocalSttModels(): Promise<LocalSttModelInfo[]> {
  return invoke<LocalSttModelInfo[]>("list_local_stt_models");
}

export async function listLocalSttFamilies(): Promise<LocalSttFamilyInfo[]> {
  return invoke<LocalSttFamilyInfo[]>("list_local_stt_families");
}

export async function describeLocalSttVariant(
  family: LocalSttFamily,
  quant: LocalSttQuant,
): Promise<LocalSttVariantInfo> {
  return invoke<LocalSttVariantInfo>("describe_local_stt_variant", { family, quant });
}

export async function downloadWhisperModel(model: WhisperModelKind): Promise<string> {
  return invoke<string>("download_whisper_model", { model });
}

export async function downloadLocalSttModel(model: LocalSttModelKind): Promise<string> {
  return invoke<string>("download_local_stt_model", { model });
}

export async function downloadLocalSttVariant(
  family: LocalSttFamily,
  quant: LocalSttQuant,
): Promise<string> {
  return invoke<string>("download_local_stt_variant", { family, quant });
}

export async function getSileroTeModelStatus(): Promise<SileroTeModelStatus> {
  return invoke<SileroTeModelStatus>("get_silero_te_model_status");
}

export async function downloadSileroTeModel(): Promise<string> {
  return invoke<string>("download_silero_te_model");
}

export async function getSileroVadModelStatus(): Promise<SileroVadModelStatus> {
  return invoke<SileroVadModelStatus>("get_silero_vad_model_status");
}

export async function downloadSileroVadModel(): Promise<string> {
  return invoke<string>("download_silero_vad_model");
}

const LOCAL_STT_FAMILY_ALIASES: Record<string, LocalSttFamily> = {
  qwen3_asr06b: "qwen3_asr_0_6b",
  qwen3_asr17b: "qwen3_asr_1_7b",
  parakeet_tdt06b_v3: "parakeet_tdt_0_6b_v3",
  gigaam_v3_e2e_rnnt: "giga_am_v3_e2e_rnnt",
  gigaam_v3_e2e_ctc: "giga_am_v3_e2e_ctc",
  canary_qwen_25b: "canary_qwen_2_5b",
  granite_speech_338b: "granite_speech_3_3_8b",
};

export function normalizeLocalSttFamily(family: string): LocalSttFamily {
  return (LOCAL_STT_FAMILY_ALIASES[family] ?? family) as LocalSttFamily;
}

export function isWhisperSttFamily(family: LocalSttFamily | string): boolean {
  return normalizeLocalSttFamily(String(family)).startsWith("whisper_");
}

export function isSidecarSttFamily(family: LocalSttFamily | string): boolean {
  const normalized = normalizeLocalSttFamily(String(family));
  return normalized === "canary_qwen_2_5b" || normalized === "granite_speech_3_3_8b";
}

export function isSherpaSttFamily(family: LocalSttFamily | string): boolean {
  return !isWhisperSttFamily(family) && !isSidecarSttFamily(family);
}

export type LocalWhisperBeamSizeContext = Pick<
  AppSettings,
  "transcription_provider" | "local_stt_family" | "local_stt_model" | "local_stt_quant"
>;

/** Beam search applies only to local whisper.cpp STT (not Sherpa or cloud). */
export function isLocalWhisperBeamSizeActive(
  settings: LocalWhisperBeamSizeContext,
  options?: { whisperCompiled?: boolean },
): boolean {
  if (settings.transcription_provider !== "local") {
    return false;
  }
  if (options?.whisperCompiled === false) {
    return false;
  }
  return isWhisperSttFamily(effectiveLocalSttFamily(settings));
}

const WHISPER_MODEL_TO_FAMILY: Record<WhisperModelKind, LocalSttFamily> = {
  base: "whisper_base",
  small: "whisper_small",
  medium: "whisper_medium",
  large_v3_turbo: "whisper_large_v3_turbo",
  large_v3: "whisper_large_v3",
};

/** Primary legacy kind for a family (quant does not change Whisper legacy ids). */
export function localSttModelKindForFamily(family: LocalSttFamily): LocalSttModelKind {
  switch (normalizeLocalSttFamily(family)) {
    case "whisper_small":
      return "small";
    case "whisper_medium":
      return "medium";
    case "whisper_large_v3_turbo":
      return "large_v3_turbo";
    case "whisper_large_v3":
      return "large_v3";
    case "parakeet_tdt_0_6b_v3":
      return "parakeet_tdt_0_6b_v3";
    case "qwen3_asr_0_6b":
      return "qwen3_asr_0_6b";
    case "qwen3_asr_1_7b":
      return "qwen3_asr_1_7b";
    case "giga_am_v3_e2e_rnnt":
      return "giga_am_v3_e2e_rnnt";
    case "giga_am_v3_e2e_ctc":
      return "giga_am_v3_e2e_ctc";
    case "canary_qwen_2_5b":
      return "canary_qwen_2_5b";
    case "granite_speech_3_3_8b":
      return "granite_speech_3_3_8b";
    case "sherpa_streaming_zipformer_en":
      return "sherpa_streaming_zipformer_en";
    case "sherpa_streaming_zipformer_ru":
      return "sherpa_streaming_zipformer_ru";
    default:
      return "base";
  }
}

export function isSherpaSttModel(model: LocalSttModelKind): boolean {
  return (
    model === "parakeet_tdt_0_6b_v3" ||
    model === "qwen3_asr_0_6b" ||
    model === "qwen3_asr_1_7b" ||
    model === "giga_am_v3_e2e_rnnt" ||
    model === "giga_am_v3_e2e_ctc" ||
    model === "sherpa_streaming_zipformer_en" ||
    model === "sherpa_streaming_zipformer_ru"
  );
}

export function isSidecarSttModel(model: LocalSttModelKind): boolean {
  return model === "canary_qwen_2_5b" || model === "granite_speech_3_3_8b";
}

export function localSttFamilyFromModel(model: LocalSttModelKind): LocalSttFamily {
  if (isWhisperSttModel(model)) {
    return WHISPER_MODEL_TO_FAMILY[model];
  }
  if (model === "parakeet_tdt_0_6b_v3") {
    return "parakeet_tdt_0_6b_v3";
  }
  if (model === "qwen3_asr_0_6b") {
    return "qwen3_asr_0_6b";
  }
  if (model === "qwen3_asr_1_7b") {
    return "qwen3_asr_1_7b";
  }
  if (model === "giga_am_v3_e2e_rnnt") {
    return "giga_am_v3_e2e_rnnt";
  }
  if (model === "giga_am_v3_e2e_ctc") {
    return "giga_am_v3_e2e_ctc";
  }
  if (model === "canary_qwen_2_5b") {
    return "canary_qwen_2_5b";
  }
  if (model === "granite_speech_3_3_8b") {
    return "granite_speech_3_3_8b";
  }
  if (model === "sherpa_streaming_zipformer_en") {
    return "sherpa_streaming_zipformer_en";
  }
  if (model === "sherpa_streaming_zipformer_ru") {
    return "sherpa_streaming_zipformer_ru";
  }
  return "whisper_base";
}

/**
 * Use stored family/quant for the UI; only override when legacy `local_stt_model`
 * disagrees across Whisper vs Sherpa (broken config after migration).
 */
export type LocalSttFamilyResolution = Pick<AppSettings, "local_stt_family" | "local_stt_model">;

export function effectiveLocalSttFamily(settings: LocalSttFamilyResolution): LocalSttFamily {
  const family = normalizeLocalSttFamily(settings.local_stt_family ?? "whisper_base");
  const model = settings.local_stt_model;

  if (
    (isSherpaSttModel(model) || isSidecarSttModel(model)) &&
    isWhisperSttFamily(family)
  ) {
    return localSttFamilyFromModel(model);
  }
  if (isWhisperSttModel(model) && (isSherpaSttFamily(family) || isSidecarSttFamily(family))) {
    return WHISPER_MODEL_TO_FAMILY[model];
  }

  return family;
}

export function defaultQuantsForFamily(family: LocalSttFamily): LocalSttQuant[] {
  if (isWhisperSttFamily(family)) {
    return ["legacy", "q4_0", "q5", "q8_0"];
  }
  if (family === "parakeet_tdt_0_6b_v3") {
    return ["int8", "fp16", "fp32"];
  }
  if (family === "granite_speech_3_3_8b") {
    return ["q4_0", "q8_0"];
  }
  return ["int8"];
}

export function effectiveLocalSttQuant(
  family: LocalSttFamily,
  quant: LocalSttQuant | undefined,
): LocalSttQuant {
  const allowed = defaultQuantsForFamily(family);
  if (quant && allowed.includes(quant)) {
    return quant;
  }
  return allowed[0] ?? "legacy";
}

export function isWhisperSttModel(model: LocalSttModelKind): model is WhisperModelKind {
  return (
    model === "base" ||
    model === "small" ||
    model === "medium" ||
    model === "large_v3_turbo" ||
    model === "large_v3"
  );
}

export async function getWhisperModelsDir(): Promise<string> {
  return invoke<string>("get_whisper_models_dir");
}

export async function pickWhisperModelsDir(): Promise<string | null> {
  return invoke<string | null>("pick_whisper_models_dir");
}

export interface LlmModelDownloadProgress {
  downloaded: number;
  total: number | null;
  percent: number | null;
}

export interface LlmModelInfo {
  kind: LlmModelKind;
  path: string;
  exists: boolean;
  size_mb: number;
  selected: boolean;
  settings_name_i18n_key: string;
  plate_i18n_key: string;
  uses_moe_cpu_layer_offload: boolean;
}

export interface LlmModelStatus {
  path: string;
  exists: boolean;
}

export async function getLlmModelStatus(): Promise<LlmModelStatus> {
  return invoke<LlmModelStatus>("get_llm_model_status");
}

export async function listLlmModels(): Promise<LlmModelInfo[]> {
  return invoke<LlmModelInfo[]>("list_llm_models");
}

export async function downloadLlmModel(model: LlmModelKind): Promise<string> {
  return invoke<string>("download_llm_model", { model });
}

export async function getLlmModelsDir(): Promise<string> {
  return invoke<string>("get_llm_models_dir");
}

export async function pickLlmModelsDir(): Promise<string | null> {
  return invoke<string | null>("pick_llm_models_dir");
}

export async function listAiSkills(): Promise<AiSkillInfo[]> {
  return invoke<AiSkillInfo[]>("list_ai_skills");
}

export async function openAiSkillsFolder(): Promise<void> {
  return invoke<void>("open_ai_skills_folder");
}

export async function importAiSkill(fromPath: string): Promise<AiSkillInfo> {
  return invoke<AiSkillInfo>("import_ai_skill", { fromPath });
}

export async function pickAndImportAiSkill(): Promise<AiSkillInfo> {
  return invoke<AiSkillInfo>("pick_and_import_ai_skill");
}

export async function deleteAiSkill(filename: string): Promise<void> {
  return invoke<void>("delete_ai_skill", { filename });
}

export interface AppInfo {
  version_display: string;
  version_semver: string;
  hwid_hash: string;
  publisher: string;
  copyright: string;
}

export interface ThirdPartyLicense {
  name: string;
  copyright: string;
  license: string;
  url: string;
}

export async function getAppInfo(): Promise<AppInfo> {
  return invoke<AppInfo>("get_app_info");
}

export async function getThirdPartyLicenses(): Promise<ThirdPartyLicense[]> {
  return invoke<ThirdPartyLicense[]>("get_third_party_licenses");
}

export async function openAboutWindow(): Promise<void> {
  return invoke<void>("open_about_window");
}

export async function openToolsWindow(): Promise<void> {
  return invoke<void>("open_tools_window");
}

export async function openVoiceFilesToolWindow(): Promise<void> {
  return invoke<void>("open_voice_files_tool_window");
}

/** Opens the voice-files window; waits until the webview signals ready (or times out). */
export async function openVoiceFilesToolWindowAndWaitReady(): Promise<void> {
  const timeoutMs = 20_000;
  let settled = false;
  let finishReady: () => void = () => {};
  const readyPromise = new Promise<void>((resolve) => {
    finishReady = () => {
      if (!settled) {
        settled = true;
        resolve();
      }
    };
  });
  const timer = window.setTimeout(finishReady, timeoutMs);
  const unlisten = await listen(EVENTS.voiceFilesWindowReady, () => {
    window.clearTimeout(timer);
    finishReady();
  });

  try {
    await openVoiceFilesToolWindow();
    await readyPromise;
  } finally {
    window.clearTimeout(timer);
    void unlisten();
  }
}

export async function openDictationTranscriptsToolWindow(): Promise<void> {
  return invoke<void>("open_dictation_transcripts_tool_window");
}

export async function openDictationTranscriptsToolWindowAndWaitReady(): Promise<void> {
  const timeoutMs = 20_000;
  let settled = false;
  let finishReady: () => void = () => {};
  const readyPromise = new Promise<void>((resolve) => {
    finishReady = () => {
      if (!settled) {
        settled = true;
        resolve();
      }
    };
  });
  const timer = window.setTimeout(finishReady, timeoutMs);
  const unlisten = await listen(EVENTS.dictationTranscriptsWindowReady, () => {
    window.clearTimeout(timer);
    finishReady();
  });

  try {
    await openDictationTranscriptsToolWindow();
    await readyPromise;
  } finally {
    window.clearTimeout(timer);
    void unlisten();
  }
}

export type DictationTranscriptStatus = "active" | "done";

export interface DictationTranscriptEntry {
  id: string;
  sessionId: number;
  startedAtMs: number;
  updatedAtMs: number;
  status: DictationTranscriptStatus;
  text: string;
  transcriptFile?: string | null;
}

export async function listDictationTranscripts(): Promise<DictationTranscriptEntry[]> {
  return invoke<DictationTranscriptEntry[]>("list_dictation_transcripts");
}

export async function getDictationTranscript(
  id: string,
): Promise<DictationTranscriptEntry | null> {
  return invoke<DictationTranscriptEntry | null>("get_dictation_transcript", { id });
}

export async function removeDictationTranscript(
  id: string,
): Promise<DictationTranscriptEntry[]> {
  return invoke<DictationTranscriptEntry[]>("remove_dictation_transcript", { id });
}

export async function pickVoiceFiles(): Promise<string[]> {
  return invoke<string[]>("pick_voice_files");
}

export interface VoiceJobMeta {
  source: "manual" | "auto_watch" | "auto-watch";
  messenger?: string | null;
  appearedAtMs?: number | null;
  contentSha256?: string | null;
  sttLanguageOverride?: string | null;
}

export interface VoiceJob {
  id: string;
  path: string;
  fileName: string;
  status:
    | "pending"
    | "processing"
    | "done"
    | "error"
    | "speech_unrecognized"
    | "too_long"
    | "not_audio";
  meta: VoiceJobMeta;
  text: string;
  errorKey?: string | null;
  durationSecs?: number | null;
}

export interface VoiceQueueSnapshot {
  jobs: VoiceJob[];
}

export type HistoryStatus =
  | "pending"
  | "processing"
  | "done"
  | "error"
  | "speech_unrecognized"
  | "too_long"
  | "not_audio"
  | "skipped"
  | "indexed";

export interface VoiceHistoryEntry {
  id: string;
  path: string;
  fileName: string;
  source: string;
  messenger?: string | null;
  appearedAtMs: number;
  updatedAtMs: number;
  durationSecs?: number | null;
  status: HistoryStatus;
  text: string;
  errorKey?: string | null;
  contentSha256?: string | null;
}

export interface VoiceWatchPreset {
  id: string;
  labelKey: string;
  path: string | null;
  exists: boolean;
}

export interface VoiceWatchStatus {
  enabled: boolean;
  running: boolean;
  pausedForCloud: boolean;
  folderCount: number;
  foldersExisting: number;
}

export async function enqueueVoiceFiles(
  paths: string[],
  source: "manual" | "auto-watch" = "manual",
  sttLanguageOverride?: string | null,
): Promise<VoiceJob[]> {
  return invoke<VoiceJob[]>("enqueue_voice_file", {
    paths,
    source,
    stt_language_override: sttLanguageOverride ?? null,
  });
}

/** Shared file index only — does not enqueue STT (speech analysis / cross-tool sync). */
export async function registerVoiceIndexPaths(
  paths: string[],
): Promise<VoiceHistoryEntry[]> {
  return invoke<VoiceHistoryEntry[]>("register_voice_index_paths", { paths });
}

export async function getVoiceQueue(): Promise<VoiceQueueSnapshot> {
  return invoke<VoiceQueueSnapshot>("get_voice_queue");
}

export async function listVoiceHistory(): Promise<VoiceHistoryEntry[]> {
  return invoke<VoiceHistoryEntry[]>("list_voice_history");
}

export async function clearVoiceHistory(): Promise<void> {
  return invoke<void>("clear_voice_history");
}

export async function deleteVoiceHistoryEntry(
  id: string,
): Promise<VoiceHistoryEntry[]> {
  return invoke<VoiceHistoryEntry[]>("delete_voice_history_entry", { id });
}

/** Remove from index/queue UI only — does not delete the audio file on disk. */
export async function removeVoiceIndexEntry(
  id: string,
): Promise<VoiceHistoryEntry[]> {
  return invoke<VoiceHistoryEntry[]>("remove_voice_index_entry", { id });
}

export async function retryVoiceHistoryEntry(
  id: string,
  language?: string | null,
): Promise<VoiceJob> {
  return invoke<VoiceJob>("retry_voice_history_entry", {
    id,
    language: language ?? null,
  });
}

export async function getVoiceWatchPresets(): Promise<VoiceWatchPreset[]> {
  return invoke<VoiceWatchPreset[]>("get_voice_watch_presets");
}

export async function getVoiceWatchStatus(): Promise<VoiceWatchStatus> {
  return invoke<VoiceWatchStatus>("get_voice_watch_status");
}

export async function voiceWatchSetEnabled(
  enabled: boolean,
): Promise<AppSettings> {
  return invoke<AppSettings>("voice_watch_set_enabled", { enabled });
}

export async function pickVoiceWatchFolder(): Promise<string | null> {
  return invoke<string | null>("pick_voice_watch_folder");
}

export async function revealVoiceSource(path: string): Promise<void> {
  return invoke<void>("reveal_voice_source", { path });
}

export async function pickVoiceDocxSavePath(defaultName: string): Promise<string | null> {
  return invoke<string | null>("pick_voice_docx_save_path", { defaultName });
}

export async function saveVoiceResultDocx(path: string, text: string): Promise<void> {
  return invoke<void>("save_voice_result_docx", { path, text });
}

export async function voiceWatchUsesCloud(): Promise<boolean> {
  return invoke<boolean>("voice_watch_uses_cloud");
}

export interface VoiceFileTranscriptionResult {
  fileName: string;
  text: string;
  rewriteFallback: boolean;
  rewriteFallbackReason?: string | null;
  aiRewriteApplied: boolean;
  gecGrammarOnly: boolean;
  infoMessageKey?: string | null;
}

export interface VoiceFileOptions {
  sttLanguageOverride?: string | null;
  textModeOverride?: string | null;
  skipLanguagePrompt?: boolean;
}

export async function transcribeVoiceFile(
  path: string,
  options: VoiceFileOptions = {},
): Promise<VoiceFileTranscriptionResult> {
  return invoke<VoiceFileTranscriptionResult>("transcribe_voice_file", {
    path,
    options: {
      stt_language_override: options.sttLanguageOverride ?? null,
      text_mode_override: options.textModeOverride ?? null,
      skip_language_prompt: options.skipLanguagePrompt ?? false,
    },
  });
}

export type AudioSrtProgressPhase =
  | "decoding"
  | "transcribing"
  | "text_cleanup"
  | "word_alignment"
  | "diarizing"
  | "generating_subtitles"
  | "ai_rewrite"
  | "done";

export interface AudioSrtProgressPayload {
  path: string;
  phase: AudioSrtProgressPhase;
  percent?: number;
}

export type SubtitleSttCapability = "supported" | "unsupportedProvider";

export type AudioSrtSpeakerCountMode = "auto" | "exact" | "range";
export type DiarizationQuality = "fast" | "accurate";

export interface DiarizationModelDownloadProgress {
  quality: DiarizationQuality;
  downloaded: number;
  total: number | null;
  percent: number | null;
}

export interface AudioSrtOptions {
  maxLineLength?: number;
  maxLinesPerCue?: number;
  maxCueDurationMs?: number;
  minCueDurationMs?: number;
  pauseSplitMs?: number;
  globalOffsetMs?: number;
  utf8Bom?: boolean;
  useDictationTextSettings?: boolean;
  smartSplit?: boolean;
  /** 5–90: log-RMS gate between silence and speech (smart split). */
  speechGatePercent?: number;
  readingTailMs?: number;
  /** Fixed STT language for this request only (after user picks in tools UI). */
  sttLanguageOverride?: string | null;
  speakerDiarization?: boolean;
  diarizationQuality?: DiarizationQuality;
  speakerCountMode?: AudioSrtSpeakerCountMode;
  speakerExactCount?: number;
  speakerMinCount?: number;
  speakerMaxCount?: number;
  includeSpeakerNames?: boolean;
  diarizationMinSpeechSecs?: number;
  diarizationSensitivity?: number;
  /** WebVTT karaoke word highlight (same STT pass). */
  karaokeWordHighlight?: boolean;
}

export interface AudioSrtCueWord {
  text: string;
  startMs: number;
  endMs: number;
}

export interface AudioSrtSpeakerInfo {
  id: number;
  label: string;
}

export interface AudioSrtTranscriptionResult {
  fileName: string;
  srt: string;
  /** WebVTT; uses `<v Name>` when speakers are assigned. */
  vtt?: string;
  rewriteFallback: boolean;
  rewriteFallbackReason?: string | null;
  aiRewriteApplied: boolean;
  speakers?: AudioSrtSpeakerInfo[];
  cueSpeakerIds?: Array<number | null>;
  wordTimingsAvailable?: boolean;
  cueWords?: AudioSrtCueWord[][];
}

export interface DiarizationModelStatus {
  path: string;
  exists: boolean;
  sizeMb: number;
  available: boolean;
  speakrsAvailable: boolean;
  fastReady: boolean;
  accurateReady: boolean;
  accurateSizeMb: number;
  speakrsPath: string;
  needPolyvoiceDownload: boolean;
  needSpeakrsDownload: boolean;
}

export async function openAudioSrtToolWindow(): Promise<void> {
  return invoke<void>("open_audio_srt_tool_window");
}

export async function openAudioSrtToolWindowAndWaitReady(): Promise<void> {
  const timeoutMs = 20_000;
  let settled = false;
  let finishReady: () => void = () => {};
  const readyPromise = new Promise<void>((resolve) => {
    finishReady = () => {
      if (!settled) {
        settled = true;
        resolve();
      }
    };
  });
  const timer = window.setTimeout(finishReady, timeoutMs);
  const unlisten = await listen(EVENTS.audioSrtWindowReady, () => {
    window.clearTimeout(timer);
    finishReady();
  });

  try {
    await openAudioSrtToolWindow();
    await readyPromise;
  } finally {
    window.clearTimeout(timer);
    void unlisten();
  }
}

export async function getSubtitleSttCapability(): Promise<SubtitleSttCapability> {
  return invoke<SubtitleSttCapability>("get_subtitle_stt_capability");
}

export async function getLocalSttStreamingCapability(): Promise<LocalSttStreamingCapabilitySnapshot> {
  return invoke<LocalSttStreamingCapabilitySnapshot>("get_local_stt_streaming_capability");
}

export async function transcribeAudioToSrt(
  path: string,
  options: AudioSrtOptions,
): Promise<AudioSrtTranscriptionResult> {
  return invoke<AudioSrtTranscriptionResult>("transcribe_audio_to_srt", { path, options });
}

export async function getDiarizationModelStatus(): Promise<DiarizationModelStatus> {
  return invoke<DiarizationModelStatus>("get_diarization_model_status");
}

export async function downloadDiarizationModel(
  quality: DiarizationQuality = "fast",
): Promise<string> {
  return invoke<string>("download_diarization_model", { quality });
}

export async function saveSubtitleFile(
  path: string,
  content: string,
  utf8Bom: boolean,
): Promise<void> {
  return invoke<void>("save_subtitle_file", { path, content, utf8Bom });
}

export async function pickSubtitleSavePath(defaultName: string): Promise<string | null> {
  return invoke<string | null>("pick_subtitle_save_path", { defaultName });
}

export type SrtPreviewCue = import("./generated/bindings").SrtPreviewCueDto;

export async function parseSrtPreview(
  text: string,
  globalOffsetMs: number,
): Promise<SrtPreviewCue[]> {
  return commands.parseSrtPreview(text, globalOffsetMs);
}

export async function copyTextToClipboard(text: string): Promise<void> {
  return invoke<void>("copy_text_to_clipboard", { text });
}

export interface VocalSeparatorCapability {
  available: boolean;
}

export async function getVocalSeparatorCapability(): Promise<VocalSeparatorCapability> {
  return invoke<VocalSeparatorCapability>("get_vocal_separator_capability");
}

export async function openVocalSeparatorToolWindow(): Promise<void> {
  return invoke<void>("open_vocal_separator_tool_window");
}

export async function openVocalSeparatorToolWindowAndWaitReady(): Promise<void> {
  const timeoutMs = 20_000;
  let settled = false;
  let finishReady: () => void = () => {};
  const readyPromise = new Promise<void>((resolve) => {
    finishReady = () => {
      if (!settled) {
        settled = true;
        resolve();
      }
    };
  });
  const timer = window.setTimeout(finishReady, timeoutMs);
  const unlisten = await listen(EVENTS.vocalSeparatorWindowReady, () => {
    window.clearTimeout(timer);
    finishReady();
  });

  try {
    await openVocalSeparatorToolWindow();
    await readyPromise;
  } finally {
    window.clearTimeout(timer);
    void unlisten();
  }
}

export type VocalSeparatorProgressPhase =
  | "decoding"
  | "separating"
  | "writing"
  | "splitting_instruments"
  | "done";

export interface VocalSeparatorInstrumentStem {
  name: string;
  path: string;
}

export interface VocalSeparatorProgressPayload {
  path: string;
  phase: VocalSeparatorProgressPhase;
  percent?: number;
  vocalsPath?: string;
  instrumentalPath?: string;
  instrumentStems?: VocalSeparatorInstrumentStem[];
}

export interface VocalSeparatorResult {
  fileName: string;
  vocalsPath: string;
  instrumentalPath: string;
  warnings: string[];
}

export interface SplitInstrumentalResult {
  fileName: string;
  stems: VocalSeparatorInstrumentStem[];
  warnings: string[];
}

export interface VocalSeparatorOptions {
  profile?: "quality" | "fast" | "legacy" | "multi-stem";
  outputFormat?: "wav" | "flac" | "matchSource";
  outputDir?: string | null;
  normalize?: boolean;
}

export async function separateVocalFile(
  path: string,
  options: VocalSeparatorOptions = {},
): Promise<VocalSeparatorResult> {
  return invoke<VocalSeparatorResult>("separate_vocal_file", {
    path,
    options: {
      profile: options.profile ?? null,
      output_format: options.outputFormat ?? null,
      output_dir: options.outputDir ?? null,
      normalize: options.normalize ?? null,
    },
  });
}

/** Second pass on the original mix → drums/bass/guitar/piano/other (not on instrumental.wav). */
export async function splitInstrumentalFurther(
  path: string,
  options: VocalSeparatorOptions = {},
): Promise<SplitInstrumentalResult> {
  return invoke<SplitInstrumentalResult>("split_instrumental_further", {
    path,
    options: {
      profile: null,
      output_format: options.outputFormat ?? null,
      output_dir: options.outputDir ?? null,
      normalize: options.normalize ?? null,
    },
  });
}

export interface SeparationModelDownloadProgress {
  profile: "quality" | "fast" | "legacy" | "multi-stem";
  downloaded: number;
  total: number | null;
  percent: number | null;
}

export interface SeparationModelStatus {
  profile: "quality" | "fast" | "legacy" | "multi-stem";
  path: string;
  exists: boolean;
  downloadSizeMb: number;
  ramMb: number;
  vramMb: number | null;
  selected: boolean;
  hfModelPageUrl: string;
}

export async function getSeparationModelsStatus(): Promise<SeparationModelStatus[]> {
  return invoke<SeparationModelStatus[]>("get_separation_models_status");
}

export async function downloadSeparationModel(
  profile: SeparationModelStatus["profile"],
): Promise<string> {
  return invoke<string>("download_separation_model", { profile });
}

export async function pickVocalSeparatorOutputDir(): Promise<string | null> {
  return invoke<string | null>("pick_vocal_separator_output_dir");
}

export async function getDictionaryPath(): Promise<string> {
  return invoke<string>("get_dictionary_path");
}

export async function getDataStorageDir(): Promise<string> {
  return invoke<string>("get_data_storage_dir");
}

export async function pickDataStorageDir(): Promise<string | null> {
  return invoke<string | null>("pick_data_storage_dir");
}

export async function openDataStorageFolder(): Promise<void> {
  return invoke<void>("open_data_storage_folder");
}

export async function openTranscriptionDictionaryFolder(): Promise<void> {
  return openDataStorageFolder();
}

export async function pickTranscriptionDictionary(): Promise<string | null> {
  return pickDataStorageDir();
}

export type SpeechAnalysisProgressPhase =
  | "decoding"
  | "downloading_model"
  | "transcribing"
  | "analyzing"
  | "interpreting"
  | "done";

export type SpeechAnalysisCoachStatus = "available" | "skipped_unavailable" | "failed";

export interface SpeechAnalysisCoach {
  status: SpeechAnalysisCoachStatus;
  provider: string;
  summary: string;
  strengths: string[];
  improvements: string[];
  consistencyNotes: string[];
  failedMessageKey?: string | null;
}

export type SpeechAnalysisModelPolicy = "auto" | "follow_global" | "manual";

export interface SpeechAnalysisCache {
  transcript: string;
  timedSegments: Array<{
    text: string;
    startMs: number;
    endMs: number;
    words: Array<{
      text: string;
      startMs: number;
      endMs: number;
      confidence?: number | null;
    }>;
  }>;
  detectedLanguage?: string | null;
  qc: SpeechAnalysisReport["qc"];
  fluency: SpeechAnalysisReport["fluency"];
  prosody: SpeechAnalysisReport["prosody"];
  coach?: SpeechAnalysisCoach | null;
}

export interface SpeechAnalysisProgressPayload {
  path: string;
  phase: SpeechAnalysisProgressPhase;
  percent?: number;
}

export interface SpeechAnalysisReport {
  pathKey: string;
  fileName: string;
  transcript: string;
  timedSegments?: Array<SpeechAnalysisCache["timedSegments"][number]>;
  detectedLanguage?: string | null;
  qc: {
    durationMs: number;
    speechDurationMs: number;
    sampleRateHz: number;
    sourceFileSampleRateHz?: number | null;
    snrDbEstimate?: number | null;
    clipRatio: number;
    narrowband: boolean;
    reliability: "high" | "medium" | "low" | "unavailable";
    flags: string[];
  };
  meta?: {
    speechRegister: "reading" | "spontaneous";
    speechRegisterAuto: boolean;
    accumulation?: {
      profileId: string;
      profileLabel: string;
      priorNetSpeechDurationMs: number;
      priorWordCount: number;
      combinedNetSpeechDurationMs: number;
      combinedWordCount: number;
    } | null;
  };
  fluency: {
    wordCount: number;
    syllableCount: number;
    netSpeechDurationMs: number;
    speechRegister?: "reading" | "spontaneous";
    speechRegisterAuto?: boolean;
    wpmOverall?: number | null;
    wpmPhonation?: number | null;
    phonationRatio: number;
    pauseCount: number;
    meanPauseMs: number;
    longPauseCount: number;
    pauseTotalMs: number;
    minPauseMs: number;
    longPauseMs: number;
    veryLongPauseMs: number;
    pauseCountPunctuation: number;
    pauseCountMidPhrase: number;
    veryLongPauseCount: number;
    pauseMeasurementReliable: boolean;
    fillersPer100Words: number;
    fillerHits: Array<{ phrase: string; count: number }>;
    repetitionCount: number;
  };
  prosody: {
    f0MedianHz?: number | null;
    f0RangeSemitones?: number | null;
    f0StdSemitones: number;
    voicedFraction: number;
    expressiveness: "monotone" | "moderate" | "expressive";
    lowConfidence: boolean;
    f0Contour?: Array<{ timeMs: number; hz?: number | null }>;
    voiceQuality?: {
      jitterLocalPercent?: number | null;
      shimmerLocalPercent?: number | null;
      cppsDb?: number | null;
      lowConfidence: boolean;
    } | null;
  };
  intelligibility: {
    meanWordConfidence?: number | null;
    lowConfidenceWordCount: number;
    lowConfidenceWords: Array<{
      text: string;
      startMs: number;
      endMs: number;
      confidence: number;
    }>;
    reliability: "high" | "medium" | "low" | "unavailable";
  };
  articulation: {
    reliability: "high" | "medium" | "low" | "unavailable";
    unavailableReasonKey?: string | null;
    ctcVariantUsed?: string | null;
    missingCtcDownload?: { family: LocalSttFamily; quant: LocalSttQuant } | null;
    meanGop?: number | null;
    per?: number | null;
    lowGopTokenCount: number;
    alignmentTokenCount: number;
    letterBaselineErrorRatePercent?: number | null;
    weakSymbols: Array<{
      symbol: string;
      tokenCount: number;
      errorCount: number;
      errorRatePercent: number;
      excessVsBaselinePercent: number;
      lowSample: boolean;
    }>;
    topSubstitutions: Array<{ expected: string; observed: string; count: number }>;
    phonemeSegments: Array<{
      symbol: string;
      startMs: number;
      endMs: number;
      gop?: number | null;
    }>;
    wordGopHits?: Array<{
      text: string;
      startMs: number;
      endMs: number;
      gop: number;
    }>;
  };
  summary: SpeechAnalysisSummary;
  limitations: string[];
  coach?: SpeechAnalysisCoach | null;
  referenceEval?: ReferenceEvalReport | null;
  referenceText?: string | null;
}

export interface SpeechAnalysisCaveat {
  code: string;
  param?: string | null;
}

export type SpeechAnalysisDimensionStatus =
  | "available"
  | "insufficient_data"
  | "unavailable";

export type SpeechAnalysisOverallScoreMode = "hidden" | "preliminary" | "full";

export interface SpeechAnalysisSummaryDimension {
  id: string;
  status: SpeechAnalysisDimensionStatus;
  score?: number | null;
  gradeKey: string;
  detailKey?: string | null;
  reasonKey?: string | null;
  reasonRequiredSec?: number | null;
  reasonRequiredWords?: number | null;
  reasonRequiredTokens?: number | null;
}

export interface SpeechAnalysisReliability {
  level: "high" | "medium" | "low" | "unavailable";
  score: number;
  labelKey: string;
}

export interface SpeechAnalysisCoverage {
  included: number;
  total: number;
  includedIds: string[];
  missingIds: string[];
}

export interface SpeechAnalysisProblemWord {
  text: string;
  startMs: number;
  endMs: number;
  reasonKey: string;
  scoreHint?: number | null;
  context?: string | null;
}

export interface SpeechAnalysisProblems {
  sourceKey: string;
  problemWords: SpeechAnalysisProblemWord[];
  weakSymbols: Array<{
    symbol: string;
    tokenCount: number;
    errorCount: number;
    errorRatePercent: number;
    excessVsBaselinePercent: number;
    lowSample: boolean;
  }>;
  substitutions: Array<{ expected: string; observed: string; count: number }>;
  repetitionCount: number;
  repetitionExamples: Array<{
    token: string;
    context: string;
    startMs: number;
    endMs: number;
    kind: "stutter" | "emphasis" | "possible_deliberate";
  }>;
}

export interface SpeechAnalysisSummary {
  overallScoreMode: SpeechAnalysisOverallScoreMode;
  overallScore?: number | null;
  overallGradeKey: string;
  overallLabelKey: string;
  overallLabelParam?: string | null;
  overallShowGrade: boolean;
  overallCoverage?: SpeechAnalysisCoverage | null;
  overallWeakSpotId?: string | null;
  reliability: SpeechAnalysisReliability;
  dimensions: SpeechAnalysisSummaryDimension[];
  caveats: SpeechAnalysisCaveat[];
  problems: SpeechAnalysisProblems;
}

export type SpeechRegisterHint = "auto" | "reading" | "spontaneous";

export interface SpeakerProfileSummary {
  id: string;
  label: string;
  netSpeechDurationMs: number;
  wordCount: number;
  fileCount: number;
  updatedAtMs: number;
}

export interface SpeechAnalysisOptions {
  sttLanguageOverride?: string | null;
  modelPolicy?: SpeechAnalysisModelPolicy;
  manualVariant?: { family: LocalSttFamily; quant: LocalSttQuant } | null;
  fillGapsOnly?: boolean;
  autoDownloadModels?: boolean;
  cache?: SpeechAnalysisCache | null;
  enableLlmCoach?: boolean | null;
  regenerateCoach?: boolean;
  speechRegisterHint?: SpeechRegisterHint | null;
  speakerProfileId?: string | null;
  accumulateIntoProfile?: boolean;
  newSpeakerProfileLabel?: string | null;
  analysisMode?: "free" | "read_aloud";
  referenceText?: string | null;
  referencePresetId?: string | null;
}

export interface TongueTwisterPreset {
  id: string;
  title: string;
  text: string;
}

export interface ReferenceEvalReport {
  referenceWordCount: number;
  hypothesisWordCount: number;
  werPercent: number;
  cerPercent: number;
  substitutions: Array<{ expected: string; observed: string; count: number }>;
}

export function buildSpeechAnalysisCache(
  report: SpeechAnalysisReport,
): SpeechAnalysisCache {
  return {
    transcript: report.transcript,
    timedSegments: report.timedSegments ?? [],
    detectedLanguage: report.detectedLanguage ?? null,
    qc: report.qc,
    fluency: report.fluency,
    prosody: report.prosody,
    coach: report.coach ?? null,
  };
}

export type McpTransportKind = "stdio" | "http" | "sse";
export type McpServerStatus = "off" | "connecting" | "connected" | "error";
export type ConfirmMode = "auto" | "always" | "never";
export type McpAgentLlmKind = "openai" | "local";
export type RunStatus = "running" | "done" | "error" | "aborted";

export interface ServerConfig {
  id: string;
  name: string;
  transport: McpTransportKind;
  command?: string | null;
  args: string[];
  envKeys: string[];
  cwd?: string | null;
  url?: string | null;
  headerKeys: string[];
  enabled: boolean;
  confirmMode: ConfirmMode;
  disabledTools: string[];
}

export interface McpServerListItem {
  id: string;
  name: string;
  transport: McpTransportKind;
  command?: string | null;
  args: string[];
  envKeys: string[];
  cwd?: string | null;
  url?: string | null;
  headerKeys: string[];
  enabled: boolean;
  confirmMode: ConfirmMode;
  disabledTools: string[];
  status: McpServerStatus;
  statusMessage?: string | null;
  toolCount: number;
}

export interface SecretPairInput {
  key: string;
  value?: string | null;
}

export interface McpServerSetupGuide {
  guideId: string;
}

export interface ServerConfigInput {
  name: string;
  transport: McpTransportKind;
  command?: string | null;
  args: string[];
  env: SecretPairInput[];
  cwd?: string | null;
  url?: string | null;
  headers: SecretPairInput[];
  enabled: boolean;
  confirmMode: ConfirmMode;
  disabledTools: string[];
}

export interface McpAgentLlmOption {
  id: string;
  label: string;
  kind: McpAgentLlmKind;
  modelKind?: string | null;
  /** False for rewrite/grammar locals (shown disabled in MCP UI). */
  mcpAgentCapable?: boolean;
}

export interface McpConsoleSettings {
  systemPrompt: string;
  maxSteps: number;
  openaiModel: string;
  autoSubmitEnabled: boolean;
  autoSubmitPauseMs: number;
  focusHotkey: string;
  toolCallTimeoutSec: number;
  connectTimeoutSec: number;
  toolConsentGranted?: boolean;
}

export interface McpAgentRecommendedProfile {
  maxSteps: number;
  openaiModel: string;
  systemPrompt: string;
}

export interface McpConsoleSettingsResponse extends McpConsoleSettings {
  usingModelDefaults: boolean;
  recommended: McpAgentRecommendedProfile;
}

export type McpRunEvent =
  | { type: "text"; delta: string }
  | { type: "reasoning"; delta: string }
  | {
      type: "tool_call";
      id: string;
      server: string;
      tool: string;
      args: unknown;
    }
  | {
      type: "tool_result";
      id: string;
      ok: boolean;
      content: unknown;
      ms: number;
      feed_tone?: "success" | "error" | "info";
    }
  | {
      type: "confirm_request";
      id: string;
      server: string;
      tool: string;
      args: unknown;
    }
  | { type: "error"; message: string }
  | { type: "done" };

export interface McpChatSummary {
  id: string;
  title: string;
  createdAtMs: number;
  updatedAtMs: number;
  llmOptionId: string;
}

export interface McpChatDetail extends McpChatSummary {
  feed: unknown;
}

export interface RunSummary {
  id: string;
  prompt: string;
  createdAtMs: number;
  status: RunStatus;
  serverIds: string[];
  llmOptionId: string;
  finalText?: string | null;
}

export async function openMcpVoiceConsoleToolWindow(): Promise<void> {
  return invoke<void>("open_mcp_voice_console_tool_window");
}

export async function openMcpVoiceConsoleToolWindowAndWaitReady(): Promise<void> {
  const timeoutMs = 20_000;
  let settled = false;
  let finishReady: () => void = () => {};
  const readyPromise = new Promise<void>((resolve) => {
    finishReady = () => {
      if (!settled) {
        settled = true;
        resolve();
      }
    };
  });
  const timer = window.setTimeout(finishReady, timeoutMs);
  const unlisten = await listen(EVENTS.mcpVoiceConsoleWindowReady, () => {
    window.clearTimeout(timer);
    finishReady();
  });
  try {
    await openMcpVoiceConsoleToolWindow();
    await readyPromise;
  } finally {
    window.clearTimeout(timer);
    void unlisten();
  }
}

export async function listMcpServers(): Promise<McpServerListItem[]> {
  return invoke<McpServerListItem[]>("list_mcp_servers");
}

export async function resolveMcpServerSetupGuide(
  input: ServerConfigInput,
): Promise<McpServerSetupGuide> {
  return invoke<McpServerSetupGuide>("resolve_mcp_server_setup_guide", { input });
}

export async function reconnectMcpServers(): Promise<void> {
  return invoke<void>("reconnect_mcp_servers");
}

export async function addMcpServer(input: ServerConfigInput): Promise<ServerConfig> {
  return invoke<ServerConfig>("add_mcp_server", { input });
}

export async function updateMcpServer(
  id: string,
  input: ServerConfigInput,
): Promise<ServerConfig> {
  return invoke<ServerConfig>("update_mcp_server", { id, input });
}

export async function deleteMcpServer(id: string): Promise<void> {
  return invoke<void>("delete_mcp_server", { id });
}

export async function setMcpServerEnabled(id: string, enabled: boolean): Promise<void> {
  return invoke<void>("set_mcp_server_enabled", { id, enabled });
}

export async function importMcpServers(json: string): Promise<ServerConfig[]> {
  return invoke<ServerConfig[]>("import_mcp_servers_command", { json });
}

export async function listMcpAgentLlmOptions(): Promise<McpAgentLlmOption[]> {
  return invoke<McpAgentLlmOption[]>("list_mcp_agent_llm_options");
}

export async function getMcpConsoleSettings(
  llmOptionId: string,
): Promise<McpConsoleSettingsResponse> {
  return invoke<McpConsoleSettingsResponse>("get_mcp_console_settings", {
    llmOptionId,
  });
}

export async function saveMcpConsoleSettings(
  llmOptionId: string,
  settings: McpConsoleSettings,
): Promise<void> {
  return invoke<void>("save_mcp_console_settings", { llmOptionId, settings });
}

export async function createMcpChat(
  title: string,
  llmOptionId: string,
): Promise<McpChatSummary> {
  return invoke<McpChatSummary>("create_mcp_chat", { title, llmOptionId });
}

export async function listMcpChats(): Promise<McpChatSummary[]> {
  return invoke<McpChatSummary[]>("list_mcp_chats");
}

export async function getMcpChat(chatId: string): Promise<McpChatDetail> {
  return invoke<McpChatDetail>("get_mcp_chat", { chatId });
}

export async function deleteMcpChat(chatId: string): Promise<void> {
  return invoke<void>("delete_mcp_chat", { chatId });
}

export async function saveMcpChatFeed(
  chatId: string,
  feed: unknown,
): Promise<void> {
  return invoke<void>("save_mcp_chat_feed", { chatId, feed });
}

export async function listMcpRuns(limit?: number): Promise<RunSummary[]> {
  return invoke<RunSummary[]>("list_mcp_runs", { limit });
}

export async function getMcpRunEvents(runId: string): Promise<McpRunEvent[]> {
  return invoke<McpRunEvent[]>("get_mcp_run_events", { runId });
}

export async function deleteMcpRun(runId: string): Promise<void> {
  return invoke<void>("delete_mcp_run", { runId });
}

export async function clearMcpRuns(): Promise<void> {
  return invoke<void>("clear_mcp_runs");
}

export async function startMcpRun(
  chatId: string,
  prompt: string,
  llmOptionId: string,
  onEvent: import("@tauri-apps/api/core").Channel<McpRunEvent>,
): Promise<void> {
  return invoke<void>("start_mcp_run", {
    chatId,
    prompt,
    llmOptionId,
    onEvent,
  });
}

export async function abortMcpRun(): Promise<void> {
  return invoke<void>("abort_mcp_run");
}

export async function isMcpRunActive(): Promise<boolean> {
  return invoke<boolean>("is_mcp_run_active");
}

export async function confirmMcpToolCall(
  callId: string,
  allow: boolean,
): Promise<void> {
  return invoke<void>("confirm_mcp_tool_call", { callId, allow });
}

export async function openSpeechAnalysisToolWindow(): Promise<void> {
  return invoke<void>("open_speech_analysis_tool_window");
}

export async function openSpeechAnalysisToolWindowAndWaitReady(): Promise<void> {
  const timeoutMs = 20_000;
  let settled = false;
  let finishReady: () => void = () => {};
  const readyPromise = new Promise<void>((resolve) => {
    finishReady = () => {
      if (!settled) {
        settled = true;
        resolve();
      }
    };
  });
  const timer = window.setTimeout(finishReady, timeoutMs);
  const unlisten = await listen(EVENTS.speechAnalysisWindowReady, () => {
    window.clearTimeout(timer);
    finishReady();
  });

  try {
    await openSpeechAnalysisToolWindow();
    await readyPromise;
  } finally {
    window.clearTimeout(timer);
    void unlisten();
  }
}

export type SttCapability =
  | "text"
  | "word_timestamps"
  | "word_probs"
  | "ctc_posteriors"
  | "char_timing";

export type SpeechAnalysisModelInstallStatus =
  | "not_installed"
  | "downloading"
  | "verifying"
  | "installed"
  | "failed";

export interface SpeechModelStatusDto {
  variantId: string;
  family: LocalSttFamily;
  quant: LocalSttQuant;
  langTags: string[];
  priority: number;
  caps: SttCapability[];
  sizeMb: number;
  status: SpeechAnalysisModelInstallStatus;
  failedMessageKey?: string | null;
  plateI18nKey: string;
}

export interface SpeechAnalysisPlanDto {
  main?: { family: LocalSttFamily; quant: LocalSttQuant } | null;
  aux: Array<{ family: LocalSttFamily; quant: LocalSttQuant }>;
  toDownload: Array<{ family: LocalSttFamily; quant: LocalSttQuant }>;
  satisfiedCaps: SttCapability[];
  missingCaps: SttCapability[];
}

export async function listSpeechAnalysisModels(
  lang?: string | null,
): Promise<SpeechModelStatusDto[]> {
  return invoke<SpeechModelStatusDto[]>("list_speech_analysis_models", { lang });
}

export async function speechAnalysisResolvePlan(
  options: SpeechAnalysisOptions = {},
  lang?: string | null,
): Promise<SpeechAnalysisPlanDto> {
  return invoke<SpeechAnalysisPlanDto>("speech_analysis_resolve_plan", { lang, options });
}

export async function speechAnalysisLoadDiskCache(
  pathKey: string,
): Promise<SpeechAnalysisReport | null> {
  return invoke<SpeechAnalysisReport | null>("speech_analysis_load_disk_cache", { pathKey });
}

export async function listSpeechAnalysisSpeakerProfiles(): Promise<
  SpeakerProfileSummary[]
> {
  return invoke<SpeakerProfileSummary[]>("list_speech_analysis_speaker_profiles");
}

export async function createSpeechAnalysisSpeakerProfile(
  label: string,
): Promise<SpeakerProfileSummary> {
  return invoke<SpeakerProfileSummary>("create_speech_analysis_speaker_profile", {
    label,
  });
}

export async function listSpeechAnalysisTongueTwisters(): Promise<
  TongueTwisterPreset[]
> {
  return invoke<TongueTwisterPreset[]>("list_speech_analysis_tongue_twisters");
}

export async function analyzeSpeechAnalysisFile(
  path: string,
  options: SpeechAnalysisOptions = {},
): Promise<SpeechAnalysisReport> {
  return invoke<SpeechAnalysisReport>("analyze_speech_analysis_file", { path, options });
}

export async function pickSpeechAnalysisSavePath(
  defaultName: string,
  extension: string,
): Promise<string | null> {
  return invoke<string | null>("pick_speech_analysis_save_path", { defaultName, extension });
}

export async function exportSpeechAnalysisReport(
  path: string,
  report: SpeechAnalysisReport,
  format: "md",
): Promise<void> {
  return invoke<void>("export_speech_analysis_report", { path, report, format });
}

export async function subscribe<T>(
  event: string,
  handler: (payload: T) => void,
): Promise<UnlistenFn> {
  return listen<T>(event, (event) => handler(event.payload));
}
