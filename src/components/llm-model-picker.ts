import type { LlmModelDownloadProgress, LlmModelInfo, LlmModelKind, UiLocale } from "../api";
import { t } from "../i18n";
import { escapeHtml } from "../lib/html";
import type { MessageKey } from "../i18n/locales/en";
import {
  CircuitBoard,
  Crosshair,
  Gauge,
  HardDrive,
  MemoryStick,
  Sparkles,
  Zap,
  type IconNode,
} from "lucide";
import { lucideIcon } from "./lucide-icon";

type LlmModelGroup = "rewrite" | "mcp" | "grammar";

type LlmCatalogEntry = {
  group: LlmModelGroup;
  nameKey: MessageKey;
  buildKey: MessageKey;
  featuresKey: MessageKey;
  roleKey: MessageKey;
  ramGb: number;
  vramGb: number | null;
  speedTier: number;
  qualityTier: number;
  sizeMbFallback: number;
};

const LLM_CATALOG: Record<LlmModelKind, LlmCatalogEntry> = {
  qwen3_4b: {
    group: "rewrite",
    nameKey: "settings.llmModelNameQwen3_4B",
    buildKey: "settings.llmModelBuildQwen3_4B",
    featuresKey: "settings.llmModelFeaturesQwen3_4B",
    roleKey: "settings.llmModelRoleRewrite",
    ramGb: 8,
    vramGb: 6,
    speedTier: 5,
    qualityTier: 3,
    sizeMbFallback: 2_500,
  },
  t_lite_it21: {
    group: "rewrite",
    nameKey: "settings.llmModelNameTLiteIt21",
    buildKey: "settings.llmModelBuildTLiteIt21",
    featuresKey: "settings.llmModelFeaturesTLiteIt21",
    roleKey: "settings.llmModelRoleRewriteRu",
    ramGb: 10,
    vramGb: 8,
    speedTier: 3,
    qualityTier: 4,
    sizeMbFallback: 5_000,
  },
  qwen25_7b: {
    group: "rewrite",
    nameKey: "settings.llmModelNameQwen25_7B",
    buildKey: "settings.llmModelBuildQwen25_7B",
    featuresKey: "settings.llmModelFeaturesQwen25_7B",
    roleKey: "settings.llmModelRoleRewrite",
    ramGb: 12,
    vramGb: 8,
    speedTier: 2,
    qualityTier: 5,
    sizeMbFallback: 4_700,
  },
  gec08b: {
    group: "grammar",
    nameKey: "settings.llmModelNameGec08B",
    buildKey: "settings.llmModelBuildGec08B",
    featuresKey: "settings.llmModelFeaturesGec08B",
    roleKey: "settings.llmModelRoleGrammar",
    ramGb: 4,
    vramGb: null,
    speedTier: 5,
    qualityTier: 2,
    sizeMbFallback: 500,
  },
  qwen36_35b_a3b: {
    group: "mcp",
    nameKey: "settings.llmModelNameQwen36_35bA3b",
    buildKey: "settings.llmModelBuildQwen36_35bA3b",
    featuresKey: "settings.llmModelFeaturesQwen36_35bA3b",
    roleKey: "settings.llmModelRoleMcp",
    ramGb: 32,
    vramGb: 8,
    speedTier: 2,
    qualityTier: 5,
    sizeMbFallback: 22_300,
  },
  gpt_oss_20b: {
    group: "mcp",
    nameKey: "settings.llmModelNameGptOss20b",
    buildKey: "settings.llmModelBuildGptOss20b",
    featuresKey: "settings.llmModelFeaturesGptOss20b",
    roleKey: "settings.llmModelRoleMcp",
    ramGb: 16,
    vramGb: null,
    speedTier: 1,
    qualityTier: 4,
    sizeMbFallback: 11_700,
  },
  gemma4_12b: {
    group: "mcp",
    nameKey: "settings.llmModelNameGemma4_12b",
    buildKey: "settings.llmModelBuildGemma4_12b",
    featuresKey: "settings.llmModelFeaturesGemma4_12b",
    roleKey: "settings.llmModelRoleMcp",
    ramGb: 16,
    vramGb: 8,
    speedTier: 4,
    qualityTier: 3,
    sizeMbFallback: 7_200,
  },
};

const GROUP_LABEL: Record<LlmModelGroup, MessageKey> = {
  rewrite: "settings.llmGroupRewrite",
  mcp: "settings.llmGroupMcp",
  grammar: "settings.llmGroupGrammar",
};

const GROUP_ORDER: LlmModelGroup[] = ["rewrite", "mcp", "grammar"];

export function llmModelKindsForLocale(locale: UiLocale): LlmModelKind[] {
  const rewrite: LlmModelKind[] = ["qwen3_4b", "qwen25_7b"];
  const mcp: LlmModelKind[] = ["qwen36_35b_a3b", "gpt_oss_20b", "gemma4_12b"];
  const grammar: LlmModelKind[] = ["gec08b"];
  if (locale === "ru") {
    rewrite.splice(1, 0, "t_lite_it21");
  }
  return [...rewrite, ...mcp, ...grammar];
}

export function llmModelSizeMbForKind(kind: LlmModelKind, llmModels: LlmModelInfo[]): number {
  return llmModels.find((model) => model.kind === kind)?.size_mb ?? LLM_CATALOG[kind].sizeMbFallback;
}

/** Models where `local_llm_n_cpu_moe` affects load (see Rust `uses_moe_cpu_layer_offload`). */
export function llmKindSupportsMoeCpuLayers(kind: LlmModelKind): boolean {
  return kind === "qwen36_35b_a3b" || kind === "gpt_oss_20b";
}

export function llmModelUsesMoeCpuOffload(
  kind: LlmModelKind,
  llmModels: LlmModelInfo[],
): boolean {
  const entry = llmModels.find((model) => model.kind === kind);
  if (entry !== undefined) {
    return entry.uses_moe_cpu_layer_offload === true;
  }
  return llmKindSupportsMoeCpuLayers(kind);
}

function tierLabel(tier: number): string {
  const clamped = Math.max(1, Math.min(5, Math.round(tier)));
  return t("settings.sttSpecTierFormat", { tier: String(clamped) });
}

function clampTier(tier: number): number {
  return Math.max(1, Math.min(5, Math.round(tier)));
}

function specIcon(node: IconNode): string {
  return `<span class="stt-spec-icon" aria-hidden="true">${lucideIcon(node)}</span>`;
}

function renderTierSegments(tier: number, tone: "speed" | "accuracy"): string {
  const on = clampTier(tier);
  return Array.from({ length: 5 }, (_, index) => {
    const lit = index < on;
    return `<span class="stt-tier-seg ${lit ? `is-on is-${tone}` : ""}"></span>`;
  }).join("");
}

function vramLabel(vramGb: number | null): string {
  if (vramGb === null || vramGb <= 0) {
    return t("settings.sttSpecVramDash");
  }
  return t("settings.sttSpecVramValueShort", { size: String(vramGb) });
}

function parseFeatures(featuresText: string): { roleLine: string; tagline: string } {
  const parts = featuresText.split(" · ").map((part) => part.trim()).filter(Boolean);
  const head = parts[0] ?? featuresText;
  const tagline = parts.slice(1).join(" · ").trim();
  return { roleLine: head, tagline: tagline || head };
}

function formatDiskMb(sizeMb: number): string {
  return t("settings.sttSpecSizeMbValue", {
    size: Math.round(sizeMb).toLocaleString(),
  });
}

export function renderLlmModelSpec(
  kind: LlmModelKind,
  llmModels: LlmModelInfo[],
): string {
  const entry = LLM_CATALOG[kind];
  const sizeMb = llmModelSizeMbForKind(kind, llmModels);
  const modelInfo = llmModels.find((model) => model.kind === kind);
  const ready = modelInfo?.exists ?? false;
  const featuresText = t(entry.featuresKey);
  const { roleLine, tagline } = parseFeatures(featuresText);
  const roleLabel = t(entry.roleKey);
  const speedTier = clampTier(entry.speedTier);
  const qualityTier = clampTier(entry.qualityTier);

  return `
    <div class="stt-variant-spec" data-llm-variant-spec>
      <div class="stt-spec-top">
        <div class="stt-spec-cell stt-spec-disk">
          ${specIcon(HardDrive)}
          <div class="stt-spec-cell-body">
            <span class="stt-spec-label">${escapeHtml(t("settings.sttSpecDownloadLabel"))}</span>
            <span class="stt-spec-value">${escapeHtml(formatDiskMb(sizeMb))}</span>
          </div>
        </div>
        <div class="stt-spec-mem-cols">
          <div class="stt-spec-cell stt-spec-ram">
            ${specIcon(MemoryStick)}
            <div class="stt-spec-cell-body">
              <span class="stt-spec-label">${escapeHtml(t("settings.sttSpecRamLabel"))}</span>
              <span class="stt-spec-value">${escapeHtml(t("settings.sttSpecRamValue", { size: String(entry.ramGb) }))}</span>
            </div>
          </div>
          <div class="stt-spec-cell stt-spec-vram">
            ${specIcon(CircuitBoard)}
            <div class="stt-spec-cell-body">
              <span class="stt-spec-label">${escapeHtml(t("settings.sttSpecVramGpuLabel"))}</span>
              <span class="stt-spec-value">${escapeHtml(vramLabel(entry.vramGb))}</span>
            </div>
          </div>
        </div>
      </div>
      <div class="stt-spec-bottom">
        <div class="stt-spec-metric stt-spec-speed">
          ${specIcon(Gauge)}
          <div class="stt-spec-metric-body">
            <span class="stt-spec-label">${escapeHtml(t("settings.llmSpecSpeed"))}</span>
            <span class="stt-spec-metric-value">${escapeHtml(tierLabel(speedTier))}</span>
            <div class="stt-tier-bar">${renderTierSegments(speedTier, "speed")}</div>
          </div>
        </div>
        <div class="stt-spec-metric stt-spec-accuracy">
          ${specIcon(Crosshair)}
          <div class="stt-spec-metric-body">
            <span class="stt-spec-label">${escapeHtml(t("settings.llmSpecQuality"))}</span>
            <span class="stt-spec-metric-value">${escapeHtml(tierLabel(qualityTier))}</span>
            <div class="stt-tier-bar">${renderTierSegments(qualityTier, "accuracy")}</div>
          </div>
        </div>
        <div class="stt-spec-metric stt-spec-lang">
          ${specIcon(Sparkles)}
          <div class="stt-spec-metric-body stt-spec-lang-body">
            <span class="stt-spec-value stt-spec-lang-value">${escapeHtml(roleLabel)}</span>
            <span class="stt-spec-lang-sub">${escapeHtml(roleLine)}</span>
          </div>
        </div>
        <div class="stt-spec-metric stt-spec-tagline">
          ${specIcon(Zap)}
          <p class="stt-spec-tagline-text">${escapeHtml(tagline)}</p>
        </div>
      </div>
      ${
        ready
          ? ""
          : `<p class="field-hint stt-spec-not-downloaded">${escapeHtml(t("settings.llmVariantNotDownloaded"))}</p>`
      }
    </div>
  `;
}

function renderModelOptions(kinds: LlmModelKind[], selected: LlmModelKind): string {
  const byGroup = new Map<LlmModelGroup, LlmModelKind[]>();
  for (const kind of kinds) {
    const group = LLM_CATALOG[kind].group;
    const list = byGroup.get(group) ?? [];
    list.push(kind);
    byGroup.set(group, list);
  }

  return GROUP_ORDER.filter((group) => (byGroup.get(group)?.length ?? 0) > 0)
    .map((group) => {
      const items = byGroup.get(group) ?? [];
      const options = items
        .map((kind) => {
          const name = t(LLM_CATALOG[kind].nameKey);
          return `<option value="${kind}" ${kind === selected ? "selected" : ""}>${escapeHtml(name)}</option>`;
        })
        .join("");
      return `<optgroup label="${escapeHtml(t(GROUP_LABEL[group]))}">${options}</optgroup>`;
    })
    .join("");
}

function renderBuildSelect(kind: LlmModelKind): string {
  const build = t(LLM_CATALOG[kind].buildKey);
  return `
    <label class="field">
      <span>${escapeHtml(t("settings.llmModelBuild"))}</span>
      <select data-llm-build-select disabled aria-readonly="true" tabindex="-1">
        <option value="default" selected>${escapeHtml(build)}</option>
      </select>
    </label>
  `;
}

function formatLlmDownloadHint(progress: LlmModelDownloadProgress): string {
  if (progress.percent !== null && progress.percent >= 0) {
    return t("settings.downloadingWhisper", { percent: Math.round(progress.percent) });
  }
  const downloadedMb = (progress.downloaded / (1024 * 1024)).toFixed(1);
  return t("settings.downloadingWhisperUnknown", { downloaded: downloadedMb });
}

function renderLlmDownloadAction(
  kind: LlmModelKind,
  llmModels: LlmModelInfo[],
  llmModelDownload: LlmModelDownloadProgress | null,
  downloadProgressPercent: number | null,
): string {
  const exists = llmModels.find((model) => model.kind === kind)?.exists ?? false;
  const downloading = llmModelDownload !== null;

  if (downloading && downloadProgressPercent !== null && downloadProgressPercent >= 100) {
    return "";
  }

  if (downloading && llmModelDownload) {
    return `
      <div class="llm-download" data-llm-download>
        <div class="field-row">
          <span class="field-hint" data-llm-download-hint>${escapeHtml(formatLlmDownloadHint(llmModelDownload))}</span>
        </div>
        <div
          class="download-progress"
          data-llm-download-progress
          role="progressbar"
          aria-valuemin="0"
          aria-valuemax="100"
          aria-valuenow="${downloadProgressPercent ?? 0}"
        >
          <div
            class="download-progress-bar ${downloadProgressPercent === null ? "is-indeterminate" : ""}"
            data-llm-download-bar
            style="${downloadProgressPercent === null ? "" : `width: ${downloadProgressPercent}%;`}"
          ></div>
        </div>
      </div>
    `;
  }

  if (exists) {
    return "";
  }

  return `
    <div class="field-row model-action">
      <button type="button" class="btn-secondary" data-download-llm-model>
        ${escapeHtml(t("settings.downloadLlmModel"))}
      </button>
    </div>
  `;
}

function renderLlmHeavyWarning(kind: LlmModelKind, llmModels: LlmModelInfo[]): string {
  const meta = LLM_CATALOG[kind];
  if (!meta) {
    return `<div data-llm-heavy-warning hidden></div>`;
  }
  const modelName = t(meta.nameKey);
  if (kind === "gpt_oss_20b") {
    return `<div class="llm-heavy-warning" data-llm-heavy-warning role="alert">${escapeHtml(
      t("settings.llmHeavyWarningCpuOnly", { model: modelName }),
    )}</div>`;
  }
  if (meta.group === "mcp" || meta.sizeMbFallback >= 7_000) {
    const info = llmModels.find((m) => m.kind === kind);
    const sizeMb = info?.size_mb ?? meta.sizeMbFallback;
    const sizeLabel = sizeMb >= 1000 ? `~${(sizeMb / 1000).toFixed(1)} GB` : `~${Math.round(sizeMb)} MB`;
    return `<div class="llm-heavy-warning" data-llm-heavy-warning role="alert">${escapeHtml(
      t("settings.llmHeavyWarningLarge", { model: modelName, size: sizeLabel }),
    )}</div>`;
  }
  return `<div data-llm-heavy-warning hidden></div>`;
}

export function renderLlmModelPicker(
  kind: LlmModelKind,
  locale: UiLocale,
  llmModels: LlmModelInfo[],
  llmModelDownload: LlmModelDownloadProgress | null,
  downloadProgressPercent: number | null,
): string {
  const kinds = llmModelKindsForLocale(locale);
  const effectiveKind = kinds.includes(kind) ? kind : kinds[0] ?? "qwen3_4b";

  return `
    <div class="stt-model-picker llm-model-picker" data-llm-model-picker>
      <div class="stt-model-picker-row">
        <label class="field">
          <span>${escapeHtml(t("settings.llmModelProfile"))}</span>
          <select name="local_llm_model" data-llm-model-select>
            ${renderModelOptions(kinds, effectiveKind)}
          </select>
        </label>
        ${renderBuildSelect(effectiveKind)}
      </div>
      ${renderLlmModelSpec(effectiveKind, llmModels)}
      ${renderLlmHeavyWarning(effectiveKind, llmModels)}
      ${renderLlmDownloadAction(effectiveKind, llmModels, llmModelDownload, downloadProgressPercent)}
    </div>
  `;
}

export function updateLlmModelPickerUi(form: HTMLFormElement, llmModels: LlmModelInfo[]): void {
  const select = form.querySelector<HTMLSelectElement>('select[name="local_llm_model"]');
  if (!select) {
    return;
  }

  const kind = select.value as LlmModelKind;
  const existingSpec = form.querySelector("[data-llm-variant-spec]");
  if (existingSpec) {
    const wrapper = document.createElement("div");
    wrapper.innerHTML = renderLlmModelSpec(kind, llmModels);
    const next = wrapper.firstElementChild;
    if (next) {
      existingSpec.replaceWith(next);
    }
  }

  const existingWarning = form.querySelector("[data-llm-heavy-warning]");
  if (existingWarning) {
    const wrapper = document.createElement("div");
    wrapper.innerHTML = renderLlmHeavyWarning(kind, llmModels);
    const next = wrapper.firstElementChild;
    if (next) {
      existingWarning.replaceWith(next);
    }
  }

  const buildSelect = form.querySelector<HTMLSelectElement>("[data-llm-build-select]");
  if (buildSelect && LLM_CATALOG[kind]) {
    const build = t(LLM_CATALOG[kind].buildKey);
    buildSelect.innerHTML = `<option value="default" selected>${escapeHtml(build)}</option>`;
  }
}
