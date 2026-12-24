import { openUrl } from "@tauri-apps/plugin-opener";

import logoUrl from "./assets/logo.png";

import {
  clearActivityLog,
  clearApiKey,
  EVENTS,
  getActivityLog,
  getDevices,
  getLoopbackApps,
  forceUnloadLocalModels,
  getDiagnostics,
  getHomemakerHotkeyPresets,
  getHomemakerLocalSetup,
  prewarmMicrophone,
  prewarmLocalModels,
  setApiKey,
  downloadLlmModel,
  downloadSileroTeModel,
  downloadSileroVadModel,
  describeLocalSttVariant,
  downloadLocalSttVariant,
  getSileroTeModelStatus,
  getSileroVadModelStatus,
  listLocalSttFamilies,
  getDataStorageDir,
  getLlmModelsDir,
  getLlmModelStatus,
  getDictionaryPath,
  openAboutWindow,
  getWhisperModelsDir,
  pickDataStorageDir,
  listAiSkills,
  listLlmModels,
  listTranscriptionLanguages,
  listLocalSttModels,
  deleteAiSkill,
  pickAndImportAiSkill,
  getSettings,
  getStatus,
  getWhisperModelStatus,
  recoverEngine,
  updateSettings,
  hasApiKey,
  type AppSettings,
  type SettingsPatch,
  type LlmModelKind,
  type TextProcessingMode,
  effectiveLocalSttFamily,
  effectiveLocalSttQuant,
  isLocalWhisperBeamSizeActive,
  localSttModelKindForFamily,
  type LocalSttFamily,
  subscribe,
  type ActivityLogEntry,
  type StatusSnapshot,
  type TranscriptionCompletedPayload,
} from "./api";
import { bindHotkeyInputs } from "./components/hotkey-input";
import { showConfirmDialog } from "./components/confirm-dialog";
import { FALLBACK_HOMEMAKER_HOTKEY_PRESETS } from "./components/homemaker-hotkeys";
import {
  effectiveDataStorage,
  isHomemakerMode,
  readHomemakerForm,
  renderHomemakerSettings,
} from "./components/homemaker-settings";
import { renderHomemakerConfigBanner } from "./components/homemaker-loading-banner";
import { ensureHomemakerSileroAssets } from "./components/homemaker-silero-download";
import { mountRotatingTagline } from "./components/rotating-tagline";
import { startMicLevelMonitor } from "./components/mic-meter";
import {
  bindVadThresholdPanel,
  ensureSileroVadDownloadUi,
  updateSileroVadDownloadUi,
} from "./components/vad-threshold-panel";
import { syncVadGraphPolling } from "./components/vad-monitor";
import {
  bindStatusEventsPanel,
  isStatusEventsOpen,
  setStatusEventsOpen,
} from "./components/status-events";
import { bindStatusQuickSettings } from "./components/status-quick-settings";
import {
  quantsForFamilyFromCatalog,
  readLocalSttQuantFromForm,
} from "./components/stt-model-picker";
import {
  AI_TEXT_MODES,
  bindSegmentationMsSliders,
  readWeakPcFormFields,
  renderSettingsForm,
  updateDataStoragePathDom,
  renderTabBar,
  settingsToForm,
  textModeHintKey,
  ensureSileroTeDownloadUi,
  needsOpenAiApiKeyForProviders,
  updateLlmDownloadUi,
  updateSileroTeDownloadUi,
  updateWhisperDownloadUi,
  syncLlmMoeFieldUi,
} from "./components/settings";
import { updateLlmModelPickerUi } from "./components/llm-model-picker";
import {
  bindStandardOnboardingBanner,
  renderStandardOnboardingBanner,
} from "./components/first-run-hint";
import {
  mountUpdateBannerSlot,
  runStartupUpdateCheck,
} from "./components/update-banner";
import {
  renderCompactStatusBar,
  renderErrorBanner,
  renderStatusBar,
  renderUsageHint,
  updateActivityLogDom,
} from "./components/status";
import {
  bindStatusDashboardActions,
  syncStatusDashboardLifecycle,
} from "./components/status-dashboard";
import { APP_VERSION_DISPLAY } from "./generated/version";
import { bindToolsList, renderToolsPanelEmbedded } from "./components/tools-list";
import { bindUiModeSwitch, renderUiModeLink } from "./components/ui-mode-switch";
import { formatAppError, getLocale, setLocale, subscribeLocale, t } from "./i18n";
import { escapeHtml } from "./lib/html";
import { skillCatalogUrl } from "./lib/skill-catalog-url";
import {
  flushPersistSettings,
  schedulePersistSettings,
} from "./settings-persist";
import {
  getState,
  patchState,
  setActiveTab,
  setError,
  setSettings,
  setStatus,
  setToolsPanelOpen,
  subscribe as subscribeUi,
  type SettingsTab,
} from "./state";

function captureActivePanelScroll(): number {
  return (
    document.querySelector<HTMLElement>(".tab-panel.active")?.scrollTop ??
    document.querySelector<HTMLElement>(".homemaker-panel")?.scrollTop ??
    document.querySelector<HTMLElement>(".tools-in-main-body")?.scrollTop ??
    0
  );
}

function afterNextPaint(): Promise<void> {
  return new Promise((resolve) => {
    requestAnimationFrame(() => requestAnimationFrame(() => resolve()));
  });
}

function bindSileroModelDownloadButtons(scope: ParentNode): void {
  scope.querySelector<HTMLButtonElement>("[data-download-silero-te-model]")?.addEventListener("click", () => {
    if (getState().sileroTeModelDownload) {
      return;
    }

    const initial = { downloaded: 0, total: null, percent: null as number | null };
    patchState({ sileroTeModelDownload: initial, lastError: null });

    void (async () => {
      const started = performance.now();
      try {
        await afterNextPaint();
        document
          .querySelector("[data-silero-te-download]")
          ?.scrollIntoView({ block: "nearest", behavior: "smooth" });
        await downloadSileroTeModel();
        await waitMinDownloadVisible(started);
        patchState({
          sileroTeModel: await getSileroTeModelStatus(),
          sileroTeModelDownload: null,
        });
        updateSileroTeDownloadUi(null);
      } catch (error) {
        patchState({ sileroTeModelDownload: null });
        updateSileroTeDownloadUi(null);
        const message = error instanceof Error ? error.message : String(error);
        setError({ code: "silero_te_download", message });
      }
    })();
  });

  scope.querySelector<HTMLButtonElement>("[data-download-silero-vad-model]")?.addEventListener("click", () => {
    if (getState().sileroVadModelDownload) {
      return;
    }

    const vadInitial = { downloaded: 0, total: null, percent: null as number | null };
    patchState({ sileroVadModelDownload: vadInitial, lastError: null });

    void (async () => {
      const started = performance.now();
      try {
        await afterNextPaint();
        await downloadSileroVadModel();
        await waitMinDownloadVisible(started);
        patchState({
          sileroVadModel: await getSileroVadModelStatus(),
          sileroVadModelDownload: null,
        });
        await recoverEngine();
        patchState({ diagnostics: await getDiagnostics() });
      } catch (error) {
        patchState({ sileroVadModelDownload: null });
        const message = error instanceof Error ? error.message : String(error);
        setError({ code: "silero_vad_download", message });
      }
    })();
  });
}

async function waitMinDownloadVisible(startedMs: number, minMs = 500): Promise<void> {
  const wait = minMs - (performance.now() - startedMs);
  if (wait > 0) {
    await new Promise((resolve) => setTimeout(resolve, wait));
  }
}

function restoreActivePanelScroll(scrollTop: number): void {
  const panel = document.querySelector<HTMLElement>(".tab-panel.active");
  if (panel) {
    panel.scrollTop = scrollTop;
    return;
  }
  const toolsBody = document.querySelector<HTMLElement>(".tools-in-main-body");
  if (toolsBody) {
    toolsBody.scrollTop = scrollTop;
    return;
  }
  const homemakerPanel = document.querySelector<HTMLElement>(".homemaker-panel");
  if (homemakerPanel) {
    homemakerPanel.scrollTop = scrollTop;
  }
}

function render(): void {
  const root = document.querySelector<HTMLDivElement>("#app");
  if (!root) {
    return;
  }

  const scrollTop = captureActivePanelScroll();

  const {
    status,
    settings,
    devices,
    diagnostics,
    hasApiKey,
    activeTab,
    lastError,
    activityLog,
    whisperModel,
    whisperModels,
    localSttFamilies,
    sttVariantInfo,
    aiSkills,
    whisperModelDownload,
    llmModel,
    llmModels,
    llmModelDownload,
    sileroTeModel,
    sileroVadModel,
    sileroTeModelDownload,
    sileroVadModelDownload,
    homemakerLocalSetup,
    homemakerHotkeyPresets,
    homemakerConfigLoading,
    toolsPanelOpen,
  } = getState();
  const homemaker = isHomemakerMode(settings);
  const uiMode = settings?.ui_mode ?? "homemaker";
  const dataStorageDir = getState().dataStorageDir;
  const selectedLlm = llmModels.find((model) => model.selected);
  const selectedStt = whisperModels.find((model) => model.selected);
  const sttModelReady =
    sttVariantInfo?.exists ??
    selectedStt?.exists ??
    whisperModel?.exists ??
    false;
  const formValues = settings
    ? settingsToForm(
        settings,
        hasApiKey,
        dataStorageDir,
        sttModelReady,
        selectedLlm?.exists ?? llmModel?.exists ?? false,
      )
    : null;

  root.innerHTML = `
    <main class="window${homemaker ? " window--standard" : ""}">
      <header class="header">
        <button
          type="button"
          class="app-logo-btn"
          data-open-about
          title="${escapeHtml(t("about.open"))}"
          aria-label="${escapeHtml(t("about.open"))}"
        >
          <img class="app-logo" src="${logoUrl}" alt="" width="44" height="44" />
        </button>
        <div class="header-text">
          <div class="header-title-line">
            <h1>${escapeHtml(t("app.title"))}</h1>
            <span class="header-meta">
              <span class="header-version" title="${escapeHtml(t("about.version", { version: APP_VERSION_DISPLAY }))}">v${escapeHtml(APP_VERSION_DISPLAY)}</span>
              ${
                diagnostics?.process_elevated
                  ? `<span class="header-admin" title="${escapeHtml(t("header.adminHint"))}">${escapeHtml(t("header.admin"))}</span>`
                  : ""
              }
            </span>
          </div>
          <p class="subtitle subtitle-rotator" aria-live="polite">
            <span class="subtitle-line" data-tagline></span>
          </p>
        </div>
        <div class="header-actions">
          ${renderUiModeLink(uiMode)}
        </div>
      </header>

      ${homemaker && homemakerConfigLoading ? renderHomemakerConfigBanner() : ""}

      ${homemaker ? renderStandardOnboardingBanner() : ""}

      ${
        homemaker
          ? renderCompactStatusBar(status)
          : `${renderStatusBar(status)}
      ${renderUsageHint(status, diagnostics)}`
      }

      ${renderErrorBanner(status, lastError)}

      ${
        toolsPanelOpen
          ? `<section class="panel panel--tools-shell">${renderToolsPanelEmbedded()}</section>`
          : settings && homemaker
            ? renderHomemakerSettings(
                settings,
                hasApiKey,
                homemakerLocalSetup,
                whisperModelDownload,
                llmModelDownload,
                homemakerHotkeyPresets.length > 0
                  ? homemakerHotkeyPresets
                  : FALLBACK_HOMEMAKER_HOTKEY_PRESETS,
                getState().aiSkills,
                homemakerConfigLoading,
                diagnostics,
                sileroTeModel,
                sileroVadModel,
                sileroTeModelDownload,
                sileroVadModelDownload,
              )
            : formValues
              ? `<section class="panel">
              ${renderTabBar(activeTab)}
              ${renderSettingsForm(formValues, devices, getState().loopbackApps, getState().loopbackSupported, activeTab, activityLog, whisperModelDownload, localSttFamilies, sttVariantInfo, aiSkills, diagnostics, llmModelDownload, llmModels, getState().transcriptionLanguages, sileroTeModel, sileroVadModel, sileroTeModelDownload, sileroVadModelDownload)}
            </section>`
              : settings
                ? `<section class="panel"><p class="hint">${escapeHtml(t("status.loading"))}</p></section>`
                : !getState().loading
                  ? `<section class="panel"><p class="hint">${escapeHtml(lastError ? formatAppError(lastError.code, lastError.message).primary : t("errors.bootstrap"))}</p></section>`
                  : ""
      }
    </main>
  `;

  bindEvents();
  restoreActivePanelScroll(scrollTop);

  if (!homemaker) {
    void syncStatusDashboardLifecycle(activeTab === "status");
    syncVadGraphPolling({
      statusTab: activeTab === "status",
      voiceTab: activeTab === "voice",
    });
  } else {
    void syncStatusDashboardLifecycle(false);
    syncVadGraphPolling({ statusTab: false, voiceTab: false });
  }
}

function syncTextModeUi(form: HTMLFormElement): void {
  const select = form.querySelector<HTMLSelectElement>(
    'select[name="text_processing_mode"]',
  );
  const hint = form.querySelector<HTMLElement>("[data-text-mode-hint]");
  if (!select || !hint) {
    return;
  }

  const mode = select.value as TextProcessingMode;
  hint.textContent = t(textModeHintKey(mode));

  const pttEnabled =
    form.querySelector<HTMLInputElement>('input[name="push_to_talk"]')?.checked ?? true;
  select.querySelectorAll("option").forEach((option) => {
    const optionMode = option.value as TextProcessingMode;
    if (AI_TEXT_MODES.has(optionMode)) {
      option.disabled = !pttEnabled;
    }
  });

  const isAiMode = AI_TEXT_MODES.has(mode);
  form.querySelectorAll<HTMLElement>("[data-ai-rewrite-section]").forEach((element) => {
    element.hidden = !isAiMode;
  });

  syncTextRewriteProviderUi(form);
  syncOpenAiApiKeyUi(form);
  syncAiSkillUi(form, mode);
}

function isAiRewriteAvailable(form: HTMLFormElement): boolean {
  const state = getState();
  const provider =
    form.querySelector<HTMLSelectElement>('select[name="text_rewrite_provider"]')
      ?.value ??
    state.settings?.text_rewrite_provider ??
    "openai";
  if (provider === "openai") {
    return state.hasApiKey;
  }
  if (!state.diagnostics?.local_llm_compiled) {
    return false;
  }
  const model =
    (form.querySelector<HTMLSelectElement>('select[name="local_llm_model"]')
      ?.value as LlmModelKind | undefined) ?? state.settings?.local_llm_model;
  const selected = state.llmModels.find((entry) => entry.kind === model);
  return selected?.exists ?? state.llmModel?.exists ?? false;
}

function syncAiSkillUi(form: HTMLFormElement, mode?: TextProcessingMode): void {
  const textMode =
    mode ??
    (form.querySelector<HTMLSelectElement>('select[name="text_processing_mode"]')
      ?.value as TextProcessingMode | undefined);
  const enabled = isAiRewriteAvailable(form) && textMode === "custom_skill";
  const field = form.querySelector<HTMLElement>("[data-ai-skill-field]");
  const skillSelect = form.querySelector<HTMLSelectElement>(
    'select[name="ai_rewrite_skill"]',
  );
  const importBtn = form.querySelector<HTMLButtonElement>("[data-import-skill]");
  const deleteBtn = form.querySelector<HTMLButtonElement>("[data-delete-skill]");
  const catalogBtn = form.querySelector<HTMLButtonElement>("[data-open-skill-catalog]");
  const hasSkillSelected = Boolean(skillSelect?.value);

  if (field) {
    field.hidden = textMode !== "custom_skill";
  }
  if (skillSelect) {
    skillSelect.disabled = !enabled;
  }
  importBtn?.toggleAttribute("disabled", !enabled);
  deleteBtn?.toggleAttribute("disabled", !enabled || !hasSkillSelected);
  catalogBtn?.toggleAttribute("disabled", !enabled);
}

function syncTranscriptionProviderUi(form: HTMLFormElement): void {
  const provider =
    form.querySelector<HTMLSelectElement>('select[name="transcription_provider"]')
      ?.value ?? "local";
  form.querySelectorAll<HTMLElement>("[data-local-model-panel]").forEach((element) => {
    element.hidden = provider !== "local";
  });
  form.querySelectorAll<HTMLElement>("[data-local-only-toggle]").forEach((element) => {
    element.hidden = provider !== "local";
  });
  syncWhisperBeamUi(form);
}

function syncWhisperBeamUi(form: HTMLFormElement): void {
  const provider =
    form.querySelector<HTMLSelectElement>('select[name="transcription_provider"]')
      ?.value ?? "local";
  const family =
    (form.querySelector<HTMLSelectElement>('select[name="local_stt_family"]')?.value ??
      "whisper_base") as LocalSttFamily;
  const quant = readLocalSttQuantFromForm(form);
  const model = localSttModelKindForFamily(family);
  const diagnostics = getState().diagnostics;
  const active = isLocalWhisperBeamSizeActive(
    {
      transcription_provider: provider,
      local_stt_family: family,
      local_stt_model: model,
      local_stt_quant: quant,
    },
    { whisperCompiled: diagnostics?.whisper_local_compiled !== false },
  );
  form.querySelectorAll<HTMLElement>("[data-whisper-beam-field]").forEach((element) => {
    element.hidden = !active;
  });
}

function syncTextRewriteProviderUi(form: HTMLFormElement): void {
  const mode =
    (form.querySelector<HTMLSelectElement>('select[name="text_processing_mode"]')
      ?.value as TextProcessingMode | undefined) ?? "basic";
  const provider =
    form.querySelector<HTMLSelectElement>('select[name="text_rewrite_provider"]')
      ?.value ?? "openai";
  const isAiMode = AI_TEXT_MODES.has(mode);
  form.querySelectorAll<HTMLElement>("[data-local-llm-panel]").forEach((element) => {
    element.hidden = !(isAiMode && provider === "local");
  });
  form.querySelectorAll<HTMLElement>("[data-openai-rewrite-model-panel]").forEach((element) => {
    element.hidden = !(isAiMode && provider === "openai");
  });
}

function syncLlmModelUi(form: HTMLFormElement): void {
  updateLlmModelPickerUi(form, getState().llmModels);
  const diagnostics = getState().diagnostics;
  syncLlmMoeFieldUi(
    form,
    getState().llmModels,
    diagnostics?.local_llm_gpu_compiled ?? false,
    diagnostics?.local_llm_compiled ?? false,
  );
}

function syncOpenAiApiKeyUi(form: HTMLFormElement): void {
  const transcriptionProvider =
    form.querySelector<HTMLSelectElement>('select[name="transcription_provider"]')
      ?.value ?? "local";
  const textMode =
    (form.querySelector<HTMLSelectElement>('select[name="text_processing_mode"]')
      ?.value as TextProcessingMode | undefined) ?? "basic";
  const textRewriteProvider =
    (form.querySelector<HTMLSelectElement>('select[name="text_rewrite_provider"]')
      ?.value ?? "openai") as import("./api").TextRewriteProvider;
  const rewriteUsesOpenAi = AI_TEXT_MODES.has(textMode) && textRewriteProvider === "openai";
  const needsKey = needsOpenAiApiKeyForProviders(
    transcriptionProvider,
    rewriteUsesOpenAi ? "openai" : "local",
    getState().hasApiKey,
  );

  form.querySelectorAll<HTMLElement>("[data-openai-api-key-panel]").forEach((element) => {
    element.hidden = !needsKey;
  });
  form.querySelectorAll<HTMLElement>("[data-openai-connections-section]").forEach((element) => {
    element.hidden = !needsKey;
  });
}

function syncAudioPreprocessUi(form: HTMLFormElement): void {
  const enabled =
    form.querySelector<HTMLInputElement>('input[name="audio_preprocess_enabled"]')
      ?.checked ?? false;
  form.querySelectorAll<HTMLElement>("[data-noise-reduction-field]").forEach((element) => {
    element.hidden = !enabled;
  });
  const nrInput = form.querySelector<HTMLInputElement>('input[name="audio_noise_reduction_enabled"]');
  if (nrInput) {
    nrInput.disabled = !enabled;
  }
}

function syncDependentSettingsUi(form: HTMLFormElement): void {
  syncCaptureModeUi(form);
  syncLoopbackCaptureUi(form);
  syncEnterPhraseUi(form);
  syncAudioPreprocessUi(form);
  syncWeakPcOptionsUi(form);
  syncTranscriptionProviderUi(form);
  syncTextRewriteProviderUi(form);
  syncOpenAiApiKeyUi(form);
  syncLlmModelUi(form);
  syncTextModeUi(form);
}

function syncWeakPcOptionsUi(form: HTMLFormElement): void {
  const enabled =
    form.querySelector<HTMLInputElement>('input[name="weak_pc_mode"]')?.checked ?? false;
  form.querySelectorAll<HTMLElement>("[data-weak-pc-options]").forEach((element) => {
    element.hidden = !enabled;
  });
}

function syncEnterPhraseUi(form: HTMLFormElement): void {
  const enabled =
    form.querySelector<HTMLInputElement>('input[name="emulate_enter"]')?.checked ??
    false;

  form.querySelectorAll<HTMLElement>(".enter-phrase-only").forEach((element) => {
    element.hidden = !enabled;
  });
}

function syncCaptureModeUi(form: HTMLFormElement): void {
  const pushToTalk =
    form.querySelector<HTMLInputElement>('input[name="push_to_talk"]')?.checked ??
    false;

  form.querySelectorAll<HTMLElement>(".ptt-only").forEach((element) => {
    element.hidden = !pushToTalk;
  });

  form.querySelectorAll<HTMLElement>(".continuous-only").forEach((element) => {
    element.hidden = pushToTalk;
  });
}

function syncLoopbackCaptureUi(form: HTMLFormElement): void {
  const captureSource =
    form.querySelector<HTMLInputElement>('input[name="capture_source"]')?.value ??
    form.querySelector<HTMLSelectElement>('select[name="capture_source"]')?.value ??
    "microphone";
  const includeLoopback =
    captureSource === "microphone_and_loopback" || captureSource === "app_loopback";
  form.querySelectorAll<HTMLElement>(".loopback-app-field").forEach((element) => {
    element.hidden = !includeLoopback;
  });
  form.querySelectorAll<HTMLButtonElement>("[data-capture-source]").forEach((button) => {
    const active = button.dataset.captureSource === captureSource;
    button.classList.toggle("icon-btn--active", active);
    button.setAttribute("aria-pressed", active ? "true" : "false");
  });
}

function applyCaptureSource(
  form: HTMLFormElement,
  next: "microphone" | "microphone_and_loopback",
): void {
  const hidden = form.querySelector<HTMLInputElement>('input[name="capture_source"]');
  if (hidden) {
    hidden.value = next;
  }
  syncLoopbackCaptureUi(form);
  const current = getState().settings;
  if (!current) {
    return;
  }
  const baseline = current;
  setSettings({ ...current, capture_source: next });
  void flushPersistSettings({ compareWith: baseline });
}

async function handleRecoverEngine(): Promise<void> {
  const button = document.querySelector<HTMLButtonElement>("[data-recover-engine]");
  if (button) {
    button.disabled = true;
  }

  try {
    const status = await recoverEngine();
    setStatus(status);
    setError(null);
    patchState({
      diagnostics: await getDiagnostics(),
      lastError: null,
    });
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    setError({
      code: "recover",
      message,
    });
  } finally {
    if (button) {
      button.disabled = false;
    }
  }
}

async function refreshHomemakerLocalSetup(): Promise<void> {
  const { settings } = getState();
  if (!settings || !isHomemakerMode(settings)) {
    patchState({ homemakerLocalSetup: null });
    return;
  }

  if (settings.transcription_provider === "local") {
    patchState({ homemakerLocalSetup: await getHomemakerLocalSetup() });
  } else {
    patchState({ homemakerLocalSetup: null });
  }
}

async function persistHomemakerSettings(form: HTMLFormElement): Promise<void> {
  const values = readHomemakerForm(form);
  const currentSettings = getState().settings;
  const switchingToLocal =
    values.homemaker_data_storage === "local" &&
    currentSettings != null &&
    effectiveDataStorage(currentSettings) !== "local";
  const capslockSupported = getState().diagnostics?.capslock_ptt_supported ?? false;
  const patch: SettingsPatch = {
    homemaker_data_storage: values.homemaker_data_storage,
    text_processing_mode: values.text_processing_mode,
    hotkey_game_mode: false,
    push_to_talk: true,
  };

  if (values.text_processing_mode === "custom_skill") {
    let skillFilename = currentSettings?.ai_rewrite_skill ?? null;
    if (!skillFilename || !getState().aiSkills.some((skill) => skill.filename === skillFilename)) {
      skillFilename = getState().aiSkills[0]?.filename ?? null;
    }
    patch.ai_rewrite_skill = skillFilename;
  }

  if (values.global_hotkey === "CapsLock" && capslockSupported) {
    patch.capslock_ptt = true;
  } else {
    patch.capslock_ptt = false;
    patch.global_hotkey = values.global_hotkey;
  }

  if (values.homemaker_data_storage === "local") {
    patch.apply_homemaker_local_setup = true;
  }

  const weakPc = readWeakPcFormFields(form);
  patch.weak_pc_mode = weakPc.weak_pc_mode;
  patch.weak_pc_spill_to_disk = weakPc.weak_pc_spill_to_disk;
  patch.weak_pc_ram_segment_cap = weakPc.weak_pc_ram_segment_cap;
  patch.weak_pc_max_disk_queue_mb = weakPc.weak_pc_max_disk_queue_mb;
  patch.weak_pc_reduce_prewarm = weakPc.weak_pc_reduce_prewarm;

  if (switchingToLocal) {
    patchState({ homemakerConfigLoading: true });
  }

  try {
    if (values.api_key) {
      await setApiKey(values.api_key);
      patchState({ hasApiKey: true });
      const apiInput = form.querySelector<HTMLInputElement>('input[name="api_key"]');
      if (apiInput) {
        apiInput.value = "";
      }
    }

    const nextSettings = await updateSettings(patch);
    setSettings(nextSettings);
    setLocale(nextSettings.ui_locale);
    await refreshHomemakerLocalSetup();
  } finally {
    if (switchingToLocal) {
      patchState({ homemakerConfigLoading: false });
    }
  }
}

function bindHomemakerEvents(form: HTMLFormElement): void {
  const onChange = (): void => {
    void persistHomemakerSettings(form).catch((error) => {
      const message = error instanceof Error ? error.message : String(error);
      setError({ code: "settings", message });
    });
  };

  form.querySelectorAll<HTMLInputElement>('input[name="homemaker_data_storage"]').forEach((input) => {
    input.addEventListener("change", onChange);
  });

  form.querySelectorAll<HTMLInputElement>('input[name="text_processing_mode"]').forEach((input) => {
    input.addEventListener("change", onChange);
  });

  form.querySelectorAll<HTMLInputElement>('input[name="homemaker_hotkey"]').forEach((input) => {
    input.addEventListener("change", onChange);
  });

  form.querySelector<HTMLInputElement>('input[name="api_key"]')?.addEventListener("change", onChange);

  form.querySelector<HTMLInputElement>('input[name="weak_pc_mode"]')?.addEventListener("change", onChange);

  form.querySelector<HTMLButtonElement>("[data-open-skill-catalog]")?.addEventListener("click", (event) => {
    event.preventDefault();
    event.stopPropagation();
    void openUrl(skillCatalogUrl(getLocale()));
  });

  form.querySelector<HTMLButtonElement>("[data-download-whisper-homemaker]")?.addEventListener("click", () => {
    if (getState().whisperModelDownload) {
      return;
    }

    void (async () => {
      const setup = getState().homemakerLocalSetup ?? (await getHomemakerLocalSetup());
      const confirmed = await showConfirmDialog({
        message: t("homemaker.downloadConfirm", {
          model: t("homemaker.downloadWhisper"),
          size: setup.whisper_size_mb,
        }),
      });
      if (!confirmed) {
        return;
      }

      patchState({
        whisperModelDownload: { downloaded: 0, total: null, percent: null },
        lastError: null,
      });

      const current = getState().settings;
      if (
        current &&
        (current.local_stt_family !== setup.local_stt_family ||
          current.local_stt_quant !== setup.local_stt_quant)
      ) {
        setSettings(
          await updateSettings({
            local_stt_family: setup.local_stt_family,
            local_stt_quant: setup.local_stt_quant,
          }),
        );
      }

      await downloadLocalSttVariant(setup.local_stt_family, setup.local_stt_quant);
      await ensureHomemakerSileroAssets();
      const settingsAfter = getState().settings;
      if (settingsAfter) {
        await refreshSttVariantInfo(settingsAfter);
      }
      patchState({
        whisperModel: await getWhisperModelStatus(),
        whisperModels: await listLocalSttModels(),
        whisperModelDownload: null,
      });
      await refreshHomemakerLocalSetup();
    })().catch((error) => {
      patchState({ whisperModelDownload: null });
      const message = error instanceof Error ? error.message : String(error);
      setError({ code: "model_download", message });
    });
  });

  form.querySelector<HTMLButtonElement>("[data-download-llm-homemaker]")?.addEventListener("click", () => {
    if (getState().llmModelDownload) {
      return;
    }

    void (async () => {
      const setup = getState().homemakerLocalSetup ?? (await getHomemakerLocalSetup());
      const confirmed = await showConfirmDialog({
        message: t("homemaker.downloadConfirm", {
          model: t("homemaker.downloadLlm"),
          size: setup.llm_size_mb,
        }),
      });
      if (!confirmed) {
        return;
      }

      const model = setup.local_llm_model;
      patchState({
        llmModelDownload: { downloaded: 0, total: null, percent: null },
        lastError: null,
      });

      const current = getState().settings;
      if (current && current.local_llm_model !== model) {
        setSettings(await updateSettings({ local_llm_model: model }));
      }

      await downloadLlmModel(model);
      await ensureHomemakerSileroAssets();
      patchState({
        llmModel: await getLlmModelStatus(),
        llmModels: await listLlmModels(),
        llmModelDownload: null,
      });
      await refreshHomemakerLocalSetup();
    })().catch((error) => {
      patchState({ llmModelDownload: null });
      const message = error instanceof Error ? error.message : String(error);
      setError({ code: "llm_model_download", message });
    });
  });

  bindSileroModelDownloadButtons(form);
}

let expertTabListenersBound = false;

function bindExpertTabListeners(): void {
  const root = document.querySelector<HTMLDivElement>("#app");
  if (!root || expertTabListenersBound) {
    return;
  }
  expertTabListenersBound = true;

  root.addEventListener("click", (event) => {
    const target = event.target;
    if (!(target instanceof Element)) {
      return;
    }
    const button = target.closest<HTMLButtonElement>(".tab[data-tab]");
    if (!button || !root.contains(button)) {
      return;
    }
    const tab = button.dataset.tab as SettingsTab | undefined;
    if (!tab) {
      return;
    }
    setActiveTab(tab);
    void syncStatusDashboardLifecycle(tab === "status");
    if (tab === "advanced") {
      void refreshDiagnostics();
    }
  });

  root.addEventListener("keydown", (event) => {
    const target = event.target;
    if (!(target instanceof HTMLButtonElement) || !target.matches(".tab[data-tab]")) {
      return;
    }
    if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") {
      return;
    }
    const tabs = Array.from(root.querySelectorAll<HTMLButtonElement>(".tab[data-tab]"));
    const index = tabs.indexOf(target);
    if (index < 0) {
      return;
    }
    event.preventDefault();
    const direction = event.key === "ArrowRight" ? 1 : -1;
    const next = tabs[(index + direction + tabs.length) % tabs.length];
    next?.click();
    next?.focus();
  });
}

function bindToolsPanelControls(): void {
  document.querySelectorAll<HTMLButtonElement>("[data-open-tools-panel]").forEach((button) => {
    button.addEventListener("click", () => {
      setToolsPanelOpen(!getState().toolsPanelOpen);
    });
  });

  document.querySelectorAll<HTMLButtonElement>("[data-close-tools-panel]").forEach((button) => {
    button.addEventListener("click", () => {
      setToolsPanelOpen(false);
    });
  });

  const toolsRoot = document.querySelector("[data-tools-panel-root]");
  if (toolsRoot) {
    bindToolsList(toolsRoot);
  }
}

function bindEvents(): void {
  const uiMode = getState().settings?.ui_mode ?? "homemaker";
  mountRotatingTagline(document.querySelector<HTMLElement>(".subtitle-rotator"), uiMode);
  bindUiModeSwitch(document, uiMode);
  bindStandardOnboardingBanner(document);
  bindStatusQuickSettings();
  bindStatusEventsPanel();
  bindStatusDashboardActions(async () => {
    try {
      await forceUnloadLocalModels();
      patchState({
        diagnostics: await getDiagnostics(),
        activityLog: await getActivityLog(),
        lastError: null,
      });
    } catch (error) {
      const raw = error instanceof Error ? error.message : String(error);
      const code = raw.includes("models_unload_busy") ? "models_unload_busy" : "models_unload";
      setError({ code, message: raw });
    }
  });

  document
    .querySelector<HTMLButtonElement>("[data-open-about]")
    ?.addEventListener("click", () => {
      void openAboutWindow().catch((error) => {
        const message = error instanceof Error ? error.message : String(error);
        setError({ code: "about_window", message });
      });
    });

  bindToolsPanelControls();

  document
    .querySelector<HTMLButtonElement>("[data-recover-engine]")
    ?.addEventListener("click", () => {
      void handleRecoverEngine();
    });

  const homemakerForm = document.querySelector<HTMLFormElement>("#homemaker-form");
  if (homemakerForm) {
    bindHomemakerEvents(homemakerForm);
    return;
  }

  const form = document.querySelector<HTMLFormElement>("#settings-form");
  if (!form) {
    return;
  }

  form.querySelectorAll<HTMLButtonElement>("[data-refresh-loopback-apps]").forEach((button) => {
    button.addEventListener("click", () => {
      void getLoopbackApps()
        .then((response) => {
          patchState({
            loopbackApps: response.apps,
            loopbackSupported: response.supported,
          });
        })
        .catch((error) => {
          const message = error instanceof Error ? error.message : String(error);
          setError({ code: "loopback_apps", message });
        });
    });
  });

  form.querySelectorAll<HTMLButtonElement>("[data-capture-source]").forEach((button) => {
    button.addEventListener("click", () => {
      const raw = button.dataset.captureSource ?? "microphone";
      const capture_source =
        raw === "microphone_and_loopback" || raw === "app_loopback"
          ? "microphone_and_loopback"
          : "microphone";
      applyCaptureSource(form, capture_source);
    });
  });

  const onSettingsChange = (): void => {
    syncLlmModelUi(form);
    schedulePersistSettings();
  };

  bindHotkeyInputs(form, onSettingsChange);
  bindVadThresholdPanel(form, onSettingsChange);
  bindSegmentationMsSliders(form);
  syncDependentSettingsUi(form);

  if (!form.dataset.eventsToggleBound) {
    form.dataset.eventsToggleBound = "1";
    form.addEventListener("click", (event) => {
      const trigger = (event.target as HTMLElement).closest("[data-toggle-status-events]");
      if (!trigger || !form.contains(trigger)) {
        return;
      }
      event.preventDefault();
      event.stopPropagation();
      setStatusEventsOpen(!isStatusEventsOpen());
    });
  }

  form.querySelector<HTMLButtonElement>("[data-download-whisper-model]")?.addEventListener("click", () => {
    if (getState().whisperModelDownload) {
      return;
    }

    const family =
      (form.querySelector<HTMLSelectElement>('select[name="local_stt_family"]')?.value ??
        "whisper_base") as LocalSttFamily;
    const quant = readLocalSttQuantFromForm(form);

    patchState({
      whisperModelDownload: { downloaded: 0, total: null, percent: null },
      lastError: null,
    });

    const current = getState().settings;
    const persistModel =
      current &&
      (current.local_stt_family !== family || current.local_stt_quant !== quant)
        ? updateSettings({ local_stt_family: family, local_stt_quant: quant }).then(setSettings)
        : Promise.resolve();

    void persistModel
      .then(() => downloadLocalSttVariant(family, quant))
      .then(async () => {
        const settings = getState().settings;
        if (settings) {
          await refreshSttVariantInfo(settings);
        }
        patchState({
          whisperModel: await getWhisperModelStatus(),
          whisperModels: await listLocalSttModels(),
          whisperModelDownload: null,
        });
      })
      .catch((error) => {
        patchState({ whisperModelDownload: null });
        const message = error instanceof Error ? error.message : String(error);
        setError({
          code: "model_download",
          message,
        });
      });
  });

  form.querySelector<HTMLButtonElement>("[data-download-llm-model]")?.addEventListener("click", () => {
    if (getState().llmModelDownload) {
      return;
    }

    const model =
      (form.querySelector<HTMLSelectElement>('select[name="local_llm_model"]')?.value ??
        "qwen3_4b") as LlmModelKind;

    patchState({
      llmModelDownload: { downloaded: 0, total: null, percent: null },
      lastError: null,
    });

    const current = getState().settings;
    const persistModel =
      current && current.local_llm_model !== model
        ? updateSettings({ local_llm_model: model }).then(setSettings)
        : Promise.resolve();

    void persistModel
      .then(() => downloadLlmModel(model))
      .then(async () => {
        patchState({
          llmModel: await getLlmModelStatus(),
          llmModels: await listLlmModels(),
          llmModelDownload: null,
        });
      })
      .catch((error) => {
        patchState({ llmModelDownload: null });
        const message = error instanceof Error ? error.message : String(error);
        setError({
          code: "llm_model_download",
          message,
        });
      });
  });

  bindSileroModelDownloadButtons(form);

  form.querySelector<HTMLButtonElement>("[data-pick-data-storage-dir]")?.addEventListener("click", () => {
    void pickDataStorageDir()
      .then(async (dir) => {
        if (!dir) {
          return;
        }

        const nextSettings = await updateSettings({
          data_storage_dir: dir,
          local_whisper_models_dir: null,
          local_llm_models_dir: null,
          transcription_dictionary_path: null,
        });
        setSettings(nextSettings);
        const dataStorageDir = await getDataStorageDir();
        updateDataStoragePathDom(dataStorageDir);
        patchState({
          dataStorageDir,
          whisperModelsDir: await getWhisperModelsDir(),
          dictionaryPath: await getDictionaryPath(),
          llmModelsDir: await getLlmModelsDir(),
          whisperModels: await listLocalSttModels(),
          whisperModel: await getWhisperModelStatus(),
          llmModels: await listLlmModels(),
          llmModel: await getLlmModelStatus(),
          sileroTeModel: await getSileroTeModelStatus().catch(() => null),
          sileroVadModel: await getSileroVadModelStatus().catch(() => null),
          lastError: null,
        });
        await refreshSttVariantInfo(nextSettings);
      })
      .catch((error) => {
        const message = error instanceof Error ? error.message : String(error);
        setError({
          code: "data_storage_dir",
          message,
        });
      });
  });

  form.querySelector<HTMLInputElement>('input[name="audio_preprocess_enabled"]')?.addEventListener("change", (event) => {
    const enabled = (event.target as HTMLInputElement).checked;
    const noiseInput = form.querySelector<HTMLInputElement>('input[name="audio_noise_reduction_enabled"]');
    if (noiseInput && !enabled) {
      noiseInput.checked = false;
    }
    syncAudioPreprocessUi(form);
  });


  form.querySelector<HTMLButtonElement>("[data-clear-api-key]")?.addEventListener("click", () => {
    void clearApiKey()
      .then(async () => {
        const input = form.querySelector<HTMLInputElement>('input[name="api_key"]');
        if (input) {
          input.value = "";
        }

        const current = getState().settings;
        const aiModes = new Set<TextProcessingMode>(["optimization", "custom_skill"]);
        const patch: SettingsPatch = {};
        if (
          current &&
          aiModes.has(current.text_processing_mode) &&
          current.text_rewrite_provider === "openai"
        ) {
          patch.text_processing_mode = "basic";
        }
        if (current?.transcription_provider === "openai") {
          patch.transcription_provider = "local";
        }
        if (Object.keys(patch).length > 0) {
          const nextSettings = await updateSettings(patch);
          setSettings(nextSettings);
        }

        patchState({
          hasApiKey: false,
          diagnostics: await getDiagnostics(),
          lastError: null,
        });
        syncDependentSettingsUi(form);
      })
      .catch((error) => {
        const message = error instanceof Error ? error.message : String(error);
        setError({
          code: "api_key",
          message,
        });
      });
  });

  form.querySelector<HTMLButtonElement>("[data-open-skill-catalog]")?.addEventListener("click", () => {
    void openUrl(skillCatalogUrl(getLocale()));
  });

  form.querySelector<HTMLButtonElement>("[data-import-skill]")?.addEventListener("click", () => {
    void pickAndImportAiSkill()
      .then(async (skill) => {
        patchState({ aiSkills: await listAiSkills() });
        const select = form.querySelector<HTMLSelectElement>('select[name="ai_rewrite_skill"]');
        if (select) {
          select.value = skill.filename;
        }
        syncAiSkillUi(form);
        schedulePersistSettings();
      })
      .catch((error) => {
        const message = error instanceof Error ? error.message : String(error);
        if (message.includes("skill_import_cancelled")) {
          return;
        }
        setError({
          code: "skill_import",
          message,
        });
      });
  });

  form.querySelector<HTMLSelectElement>('select[name="ai_rewrite_skill"]')?.addEventListener("change", () => {
    syncAiSkillUi(form);
  });

  form.querySelector<HTMLButtonElement>("[data-delete-skill]")?.addEventListener("click", () => {
    void (async () => {
      const select = form.querySelector<HTMLSelectElement>('select[name="ai_rewrite_skill"]');
      const filename = select?.value ?? "";
      if (!filename) {
        return;
      }
      const skills = getState().aiSkills ?? [];
      const skill = skills.find((entry) => entry.filename === filename);
      const label = skill?.name?.trim() || filename;
      const confirmed = await showConfirmDialog({
        message: t("settings.aiSkillDeleteConfirm", { name: label }),
        confirmLabel: t("settings.aiSkillDelete"),
      });
      if (!confirmed) {
        return;
      }
      await deleteAiSkill(filename);
      const aiSkills = await listAiSkills();
      patchState({ aiSkills });
      if (getState().settings?.ai_rewrite_skill === filename) {
        if (select) {
          select.value = aiSkills[0]?.filename ?? "";
        }
        schedulePersistSettings();
      }
      syncAiSkillUi(form);
    })().catch((error) => {
      setError({
        code: "skill_delete",
        message: error instanceof Error ? error.message : String(error),
      });
    });
  });

  form
    .querySelectorAll<HTMLSelectElement | HTMLInputElement>(
      "select, input[type='checkbox'], input[type='number'], input[type='range'][data-ms-slider], input[type='range'][data-idle-unload-slider], input[type='range'][data-weak-pc-slider], input[type='range'][data-llm-moe-slider]",
    )
    .forEach((element) => {
      element.addEventListener("change", () => {
        if (element instanceof HTMLInputElement && element.name === "push_to_talk") {
          syncCaptureModeUi(form);
          if (!element.checked) {
            const current = getState().settings;
            const aiModes = new Set<TextProcessingMode>(["optimization", "custom_skill"]);
            if (current && aiModes.has(current.text_processing_mode)) {
              const fallback: TextProcessingMode =
                current.ui_mode === "homemaker" ? "original" : "basic";
              const select = form.querySelector<HTMLSelectElement>(
                'select[name="text_processing_mode"]',
              );
              if (select) {
                select.value = fallback;
              }
              setSettings({ ...current, text_processing_mode: fallback });
              void flushPersistSettings();
            }
          }
          syncTextModeUi(form);
        }
        if (element instanceof HTMLInputElement && element.name === "emulate_enter") {
          syncEnterPhraseUi(form);
        }
        if (element instanceof HTMLInputElement && element.name === "weak_pc_mode") {
          syncWeakPcOptionsUi(form);
        }
        if (
          element instanceof HTMLSelectElement &&
          element.name === "ui_locale"
        ) {
          const locale = element.value as import("./api").UiLocale;
          const current = getState().settings;
          if (current) {
            const baseline = current;
            setSettings({ ...current, ui_locale: locale });
            setLocale(locale);
            void flushPersistSettings({ compareWith: baseline });
          } else {
            setLocale(locale);
          }
          return;
        }
        if (
          element instanceof HTMLSelectElement &&
          element.name === "text_processing_mode"
        ) {
          const mode = element.value as TextProcessingMode;
          const current = getState().settings;
          if (current) {
            const baseline = current;
            let aiRewriteSkill = current.ai_rewrite_skill;
            if (
              mode === "custom_skill" &&
              (!aiRewriteSkill || aiRewriteSkill.length === 0)
            ) {
              const firstSkill = getState().aiSkills[0];
              if (firstSkill) {
                aiRewriteSkill = firstSkill.filename;
                const skillSelect = form.querySelector<HTMLSelectElement>(
                  'select[name="ai_rewrite_skill"]',
                );
                if (skillSelect) {
                  skillSelect.value = firstSkill.filename;
                }
              }
            }
            setSettings({
              ...current,
              text_processing_mode: mode,
              ai_rewrite_skill: aiRewriteSkill,
            });
            syncTextModeUi(form);
            void flushPersistSettings({ compareWith: baseline });
          } else {
            syncTextModeUi(form);
          }
          return;
        }
        if (
          element instanceof HTMLSelectElement &&
          element.name === "transcription_provider"
        ) {
          syncDependentSettingsUi(form);
          const current = getState().settings;
          if (current) {
            const baseline = current;
            const provider = element.value;
            setSettings({ ...current, transcription_provider: provider });
            void flushPersistSettings({ compareWith: baseline });
          }
          return;
        }
        if (
          element instanceof HTMLSelectElement &&
          (element.name === "local_stt_family" || element.name === "local_stt_quant")
        ) {
          const current = getState().settings;
          if (current) {
            const baseline = current;
            const family =
              (form.querySelector<HTMLSelectElement>('select[name="local_stt_family"]')
                ?.value ?? current.local_stt_family) as LocalSttFamily;
            const quants = quantsForFamilyFromCatalog(
              getState().localSttFamilies,
              family,
            );
            let quant = readLocalSttQuantFromForm(form);
            if (element.name === "local_stt_family") {
              quant = quants.includes(quant) ? quant : quants[0] ?? "legacy";
            }
            const next = {
              ...current,
              local_stt_family: family,
              local_stt_quant: quant,
              local_stt_model: localSttModelKindForFamily(family),
            };
            setSettings(next);
            void refreshSttVariantInfo(next);
            void flushPersistSettings({ compareWith: baseline });
          }
          return;
        }
        if (
          element instanceof HTMLSelectElement &&
          element.name === "text_rewrite_provider"
        ) {
          syncDependentSettingsUi(form);
          const current = getState().settings;
          if (current) {
            const baseline = current;
            const provider = element.value as import("./api").TextRewriteProvider;
            setSettings({ ...current, text_rewrite_provider: provider });
            void flushPersistSettings({ compareWith: baseline });
          }
          return;
        }
        if (
          element instanceof HTMLSelectElement &&
          element.name === "local_llm_model"
        ) {
          syncLlmModelUi(form);
          syncTextModeUi(form);
          const current = getState().settings;
          if (current) {
            const baseline = current;
            const model = element.value as LlmModelKind;
            setSettings({ ...current, local_llm_model: model });
            void flushPersistSettings({ compareWith: baseline });
          }
          return;
        }
        if (
          element instanceof HTMLSelectElement &&
          element.name === "microphone_device"
        ) {
          const current = getState().settings;
          if (current) {
            const baseline = current;
            const device =
              element.value.length > 0 ? element.value : null;
            setSettings({ ...current, microphone_device: device });
            void flushPersistSettings({ compareWith: baseline });
          }
          return;
        }
        if (
          element instanceof HTMLSelectElement &&
          element.name === "loopback_app_pid"
        ) {
          const current = getState().settings;
          if (current) {
            const baseline = current;
            const selected = element.selectedOptions[0];
            const pid = Number(element.value);
            const name = selected?.dataset.name ?? selected?.textContent ?? "";
            const hidden = form.querySelector<HTMLInputElement>('input[name="loopback_app_name"]');
            if (hidden) hidden.value = name;
            setSettings({
              ...current,
              loopback_app_pid: Number.isFinite(pid) && pid > 0 ? pid : null,
              loopback_app_name: name.trim().length > 0 ? name.trim() : null,
            });
            void flushPersistSettings({ compareWith: baseline });
          }
          return;
        }
        if (
          element instanceof HTMLSelectElement &&
          element.name === "language"
        ) {
          const current = getState().settings;
          if (current) {
            const baseline = current;
            const language =
              element.value === "auto" ? null : element.value;
            setSettings({ ...current, language });
            void flushPersistSettings({ compareWith: baseline });
          }
          return;
        }
        onSettingsChange();
      });
    });

  form
    .querySelector<HTMLInputElement>('input[name="api_key"]')
    ?.addEventListener("blur", () => {
      void flushPersistSettings().then(() => syncDependentSettingsUi(form));
    });

  form
    .querySelector<HTMLInputElement>('input[name="enter_trigger_phrase"]')
    ?.addEventListener("change", () => {
      onSettingsChange();
    });

  form.querySelector<HTMLButtonElement>("[data-clear-log]")?.addEventListener("click", () => {
    void clearActivityLog().then(async () => {
      patchState({
        activityLog: await getActivityLog(),
        diagnostics: await getDiagnostics(),
      });
    });
  });
}

async function refreshSttVariantInfo(settings: AppSettings): Promise<void> {
  try {
    const family = effectiveLocalSttFamily(settings);
    const quant = effectiveLocalSttQuant(family, settings.local_stt_quant);
    const sttVariantInfo = await describeLocalSttVariant(family, quant);
    patchState({ sttVariantInfo });
  } catch {
    patchState({ sttVariantInfo: null });
  }
}

async function refreshDiagnostics(): Promise<void> {
  patchState({ diagnostics: await getDiagnostics() });
}

const BUSY_INVOKE_RE = /busy|try again/i;

async function invokeWithRetry<T>(
  fn: () => Promise<T>,
  attempts = 40,
  delayMs = 250,
): Promise<T> {
  let lastError: unknown;
  for (let attempt = 0; attempt < attempts; attempt++) {
    try {
      return await fn();
    } catch (error) {
      lastError = error;
      const message = error instanceof Error ? error.message : String(error);
      if (!BUSY_INVOKE_RE.test(message) || attempt === attempts - 1) {
        throw error;
      }
      await new Promise((resolve) => setTimeout(resolve, delayMs));
    }
  }
  throw lastError;
}

async function loadBootstrapSecondaryData(initialSettings: AppSettings): Promise<void> {
  try {
    const apiKeyConfigured = await invokeWithRetry(() => hasApiKey());

    const [devices, loopback, transcriptionLanguages, whisperModels, localSttFamilies, diagnostics] =
      await Promise.all([
      invokeWithRetry(() => getDevices()),
      invokeWithRetry(() => getLoopbackApps()).catch(() => ({
        supported: false,
        apps: [],
      })),
      invokeWithRetry(() => listTranscriptionLanguages()),
      invokeWithRetry(() => listLocalSttModels()),
      invokeWithRetry(() => listLocalSttFamilies()),
      invokeWithRetry(() => getDiagnostics()),
    ]);

    patchState({
      devices,
      loopbackApps: loopback.apps,
      loopbackSupported: loopback.supported,
      transcriptionLanguages,
      whisperModels,
      localSttFamilies,
      diagnostics,
      hasApiKey: apiKeyConfigured,
    });

    const [
      activityLog,
      whisperModel,
      aiSkills,
      dataStorageDir,
      whisperModelsDir,
      dictionaryPath,
      llmModel,
      llmModels,
      llmModelsDir,
      sileroTeModel,
      sileroVadModel,
      homemakerHotkeyPresets,
    ] = await Promise.all([
      invokeWithRetry(() => getActivityLog()),
      invokeWithRetry(() => getWhisperModelStatus()).catch(() => null),
      invokeWithRetry(() => listAiSkills()).catch(() => []),
      invokeWithRetry(() => getDataStorageDir()).catch(() => ""),
      invokeWithRetry(() => getWhisperModelsDir()).catch(() => ""),
      invokeWithRetry(() => getDictionaryPath()).catch(() => ""),
      invokeWithRetry(() => getLlmModelStatus()).catch(() => null),
      invokeWithRetry(() => listLlmModels()).catch(() => []),
      invokeWithRetry(() => getLlmModelsDir()).catch(() => ""),
      invokeWithRetry(() => getSileroTeModelStatus()).catch(() => null),
      invokeWithRetry(() => getSileroVadModelStatus()).catch(() => null),
      invokeWithRetry(() => getHomemakerHotkeyPresets()).catch(() => [
        ...FALLBACK_HOMEMAKER_HOTKEY_PRESETS,
      ]),
    ]);

    let effectiveSettings = initialSettings;
    if (!apiKeyConfigured && initialSettings.transcription_provider === "openai") {
      effectiveSettings = await invokeWithRetry(() =>
        updateSettings({ transcription_provider: "local" }),
      );
    }

    patchState({
      settings: effectiveSettings,
      activityLog,
      whisperModel,
      dataStorageDir,
      whisperModelsDir,
      dictionaryPath,
      llmModel,
      llmModels,
      llmModelsDir,
      aiSkills,
      sileroTeModel,
      sileroVadModel,
      homemakerHotkeyPresets,
    });

    await refreshSttVariantInfo(effectiveSettings);

    if (isHomemakerMode(effectiveSettings)) {
      await refreshHomemakerLocalSetup();
    }

    void prewarmMicrophone(effectiveSettings.microphone_device);
    if (effectiveSettings.prewarm_local_models_at_startup) {
      void prewarmLocalModels();
    }

    void runStartupUpdateCheck(
      mountUpdateBannerSlot(),
      effectiveSettings.check_updates_on_startup ?? true,
    );
  } catch (error) {
    setError({
      code: "bootstrap",
      message: error instanceof Error ? error.message : String(error),
    });
  }
}

async function bootstrap(): Promise<void> {
  bindExpertTabListeners();
  subscribeUi(() => render());
  subscribeLocale(() => render());
  startMicLevelMonitor();

  try {
    const [status, settings] = await Promise.all([
      invokeWithRetry(() => getStatus()),
      invokeWithRetry(() => getSettings()),
    ]);

    setLocale(settings.ui_locale ?? "en");

    patchState({
      status,
      settings,
      loading: false,
      lastError: null,
    });

    void loadBootstrapSecondaryData(settings);
  } catch (error) {
    patchState({ loading: false });
    setError({
      code: "bootstrap",
      message: error instanceof Error ? error.message : String(error),
    });
  }

  await subscribe<{ status: StatusSnapshot }>(EVENTS.stateChanged, (payload) => {
    setStatus(payload.status);
  });

  await subscribe<import("./api").ErrorPayload>(EVENTS.error, (payload) => {
    setError(payload);
    void refreshDiagnostics();
  });

  await subscribe<TranscriptionCompletedPayload>(EVENTS.transcriptionCompleted, () => {
    void refreshDiagnostics();
  });

  await subscribe<ActivityLogEntry[]>(EVENTS.activityLog, (entries) => {
    patchState({ activityLog: entries }, { render: false });
    updateActivityLogDom(entries);
  });

  await subscribe<import("./api").WhisperModelDownloadProgress>(
    EVENTS.whisperModelDownloadProgress,
    (progress) => {
      if (isHomemakerMode(getState().settings)) {
        patchState({ whisperModelDownload: progress });
        return;
      }
      patchState({ whisperModelDownload: progress }, { render: false });
      updateWhisperDownloadUi(progress);
    },
  );

  await subscribe<import("./api").LlmModelDownloadProgress>(
    EVENTS.llmModelDownloadProgress,
    (progress) => {
      if (progress.percent !== null && progress.percent >= 100) {
        if (isHomemakerMode(getState().settings)) {
          patchState({ llmModelDownload: null });
        } else {
          patchState({ llmModelDownload: null });
          updateLlmDownloadUi(null);
        }
        return;
      }
      if (isHomemakerMode(getState().settings)) {
        patchState({ llmModelDownload: progress });
        return;
      }
      patchState({ llmModelDownload: progress }, { render: false });
      updateLlmDownloadUi(progress);
    },
  );

  await subscribe<import("./api").SileroModelDownloadProgress>(
    EVENTS.sileroTeDownloadProgress,
    (progress) => {
      const homemaker = isHomemakerMode(getState().settings);
      patchState({ sileroTeModelDownload: progress }, { render: homemaker });
      if (!homemaker) {
        ensureSileroTeDownloadUi(progress);
        updateSileroTeDownloadUi(progress);
      }
    },
  );

  await subscribe<import("./api").SileroModelDownloadProgress>(
    EVENTS.sileroVadDownloadProgress,
    (progress) => {
      patchState({ sileroVadModelDownload: progress }, { render: false });
      ensureSileroVadDownloadUi(progress);
      updateSileroVadDownloadUi(progress);
    },
  );

  await subscribe<AppSettings>(EVENTS.settingsChanged, async (settings) => {
    setSettings(settings);
    setLocale(settings.ui_locale);
    patchState({ hasApiKey: await hasApiKey() });
    if (isHomemakerMode(settings)) {
      await refreshHomemakerLocalSetup();
    } else {
      patchState({ homemakerLocalSetup: null });
    }
  });

  await subscribe(EVENTS.skillsChanged, async () => {
    const aiSkills = await listAiSkills();
    const currentSkill = getState().settings?.ai_rewrite_skill ?? "";
    patchState({ aiSkills });

    const homemakerForm = document.querySelector<HTMLFormElement>("#homemaker-form");
    if (homemakerForm) {
      const settings = getState().settings;
      if (settings?.text_processing_mode === "custom_skill") {
        if (aiSkills.length === 0) {
          const nextSettings = await updateSettings({
            text_processing_mode: "original",
            ai_rewrite_skill: null,
          });
          setSettings(nextSettings);
        } else {
          const stillExists = aiSkills.some((skill) => skill.filename === currentSkill);
          if (!stillExists) {
            const nextSettings = await updateSettings({
              ai_rewrite_skill: aiSkills[0]?.filename ?? null,
            });
            setSettings(nextSettings);
          }
        }
      }
      render();
      return;
    }

    const form = document.querySelector<HTMLFormElement>("#settings-form");
    const select = form?.querySelector<HTMLSelectElement>('select[name="ai_rewrite_skill"]');
    if (!select) {
      return;
    }

    const stillExists = aiSkills.some((skill) => skill.filename === currentSkill);
    if (!stillExists) {
      select.value = aiSkills[0]?.filename ?? "";
      schedulePersistSettings();
      if (form) {
        syncAiSkillUi(form);
      }
    }
  });

  await subscribe<import("./api").AiSkillInfo>(EVENTS.skillImported, async (skill) => {
    const aiSkills = await listAiSkills();
    const nextSettings = await updateSettings({
      text_processing_mode: "custom_skill",
      ai_rewrite_skill: skill.filename,
    });
    setSettings(nextSettings);
    patchState({
      settings: nextSettings,
      aiSkills,
    });
    if (isHomemakerMode(nextSettings)) {
      render();
      return;
    }
    const form = document.querySelector<HTMLFormElement>("#settings-form");
    if (form) {
      const select = form.querySelector<HTMLSelectElement>('select[name="ai_rewrite_skill"]');
      if (select) {
        select.value = skill.filename;
      }
      const modeSelect = form.querySelector<HTMLSelectElement>(
        'select[name="text_processing_mode"]',
      );
      if (modeSelect) {
        modeSelect.value = "custom_skill";
      }
      syncDependentSettingsUi(form);
    }
  });

  for (const event of [
    EVENTS.listeningStarted,
    EVENTS.listeningStopped,
    EVENTS.transcriptionStarted,
    EVENTS.injectionCompleted,
  ]) {
    await subscribe(event, () => {
      void refreshDiagnostics();
    });
  }

  document.addEventListener("visibilitychange", () => {
    if (document.visibilityState === "visible") {
      void refreshDiagnostics();
    }
  });
}

export function startApp(): void {
  void bootstrap();
}
