import { Channel } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import {
  EVENTS,
  abortMcpRun,
  addMcpServer,
  confirmMcpToolCall,
  createMcpChat,
  deleteMcpChat,
  deleteMcpServer,
  getMcpChat,
  getMcpConsoleSettings,
  importMcpServers,
  isMcpRunActive,
  listMcpAgentLlmOptions,
  listMcpChats,
  listMcpServers,
  reconnectMcpServers,
  resolveMcpServerSetupGuide,
  saveMcpChatFeed,
  saveMcpConsoleSettings,
  startMcpRun,
  updateMcpServer,
  type McpAgentLlmOption,
  type McpAgentRecommendedProfile,
  type McpChatSummary,
  type McpConsoleSettings,
  type McpRunEvent,
  type McpServerListItem,
  type McpServerStatus,
  type ServerConfigInput,
} from "../api";
import { escapeHtml } from "../lib/html";
import {
  loadToolBrowserSidebarCollapsed,
  renderToolBrowserSidebar,
  saveToolBrowserSidebarCollapsed,
  toolBrowserShellClass,
  type ToolBrowserSidebarLabels,
} from "../lib/tool-browser-sidebar";
import { iconPlus, iconSend, iconStop, iconTrash } from "./icons";
import { t } from "../i18n";
import type { MessageKey } from "../i18n/locales/en";

const TOOL_ID = "mcp-voice-console";

const DEFAULT_SERVER_JSON = `{
  "mcpServers": {
    "blender": {
      "command": "cmd",
      "args": ["/c", "uvx", "mcp-for-blender"]
    }
  }
}`;

type SidebarTab = "servers" | "chats";
type ServerModalTab = "form" | "json";

type FeedItem =
  | { kind: "user"; text: string }
  | { kind: "text"; text: string }
  | { kind: "reasoning"; text: string }
  | {
      kind: "tool";
      id: string;
      serverName: string;
      tool: string;
      args: string;
      result?: string;
      ok?: boolean;
      tone?: ToolResultFeedTone;
    };

type ToolResultFeedTone = "success" | "error" | "info";

type ConfirmState = {
  id: string;
  serverName: string;
  tool: string;
  args: unknown;
};

function sidebarLabels(): ToolBrowserSidebarLabels {
  return {
    ariaLabel: t("tools.mcpVoiceConsole.sidebarTitle"),
    title: t("tools.mcpVoiceConsole.sidebarTitle"),
    collapseLabel: t("tools.mcpVoiceConsole.sidebarCollapse"),
    expandLabel: t("tools.mcpVoiceConsole.sidebarExpand"),
  };
}

const CRITICAL_RUN_ERROR_PREFIXES = [
  "tools.mcpVoiceConsole.runAborted",
  "tools.mcpVoiceConsole.noToolsConnected",
  "tools.mcpVoiceConsole.llmError",
  "tools.mcpVoiceConsole.llmNotAvailable",
  "tools.mcpVoiceConsole.llmNotForMcp",
  "tools.mcpVoiceConsole.runBusy",
  "tools.mcpVoiceConsole.confirmFailed",
  "tools.mcpVoiceConsole.runFailed",
] as const;

function isCriticalRunError(message: string): boolean {
  return CRITICAL_RUN_ERROR_PREFIXES.some((key) => message.startsWith(key));
}

function isAgentInternalFeedText(text: string): boolean {
  const trimmed = text.trim();
  if (!trimmed) {
    return true;
  }
  if (trimmed.includes("Assistant JSON:")) {
    return true;
  }
  if (/^\{\s*"(tool|answer)"\s*:/.test(trimmed) && trimmed.includes("__")) {
    return true;
  }
  if (trimmed.startsWith("{") && trimmed.includes('"tool"')) {
    return true;
  }
  return false;
}

function shouldShowRunEvent(event: McpRunEvent): boolean {
  if (event.type === "error") {
    return isCriticalRunError(event.message);
  }
  if (event.type === "reasoning") {
    return false;
  }
  return true;
}

function mcpConsoleError(message: string | null | undefined): string {
  if (!message?.trim()) {
    return "";
  }
  if (message.startsWith("localLlm.user|")) {
    return message.slice("localLlm.user|".length);
  }
  const pipe = message.indexOf("|");
  if (message.startsWith("tools.")) {
    const key = (pipe > 0 ? message.slice(0, pipe) : message) as MessageKey;
    const detail = pipe > 0 ? message.slice(pipe + 1).trim() : "";
    const base = t(key);
    return detail ? `${base}: ${detail}` : base;
  }
  return message;
}

const LOCAL_LLM_NAME_KEYS: Record<string, MessageKey> = {
  qwen3_4b: "settings.llmModelNameQwen3_4B",
  t_lite_it21: "settings.llmModelNameTLiteIt21",
  qwen25_7b: "settings.llmModelNameQwen25_7B",
  gec08b: "settings.llmModelNameGec08B",
  qwen36_35b_a3b: "settings.llmModelNameQwen36_35bA3b",
  gpt_oss_20b: "settings.llmModelNameGptOss20b",
  gemma4_12b: "settings.llmModelNameGemma4_12b",
};

function isLlmOptionDisabled(opt: McpAgentLlmOption): boolean {
  return opt.mcpAgentCapable === false;
}

const MCP_AGENT_STEPS_MIN = 5;
const MCP_AGENT_STEPS_MAX = 48;

const MCP_OPENAI_MODEL_OPTIONS: { id: string; labelKey: MessageKey }[] = [
  { id: "gpt-4.1-mini", labelKey: "tools.mcpVoiceConsole.openaiModelGpt41Mini" },
  { id: "gpt-4.1", labelKey: "tools.mcpVoiceConsole.openaiModelGpt41" },
  { id: "gpt-4o-mini", labelKey: "tools.mcpVoiceConsole.openaiModelGpt4oMini" },
  { id: "gpt-4o", labelKey: "tools.mcpVoiceConsole.openaiModelGpt4o" },
];

function clampAgentSteps(value: number): number {
  return Math.min(MCP_AGENT_STEPS_MAX, Math.max(MCP_AGENT_STEPS_MIN, Math.round(value)));
}

function llmProfileDisplayName(llmOptionId: string, options: McpAgentLlmOption[]): string {
  const option = options.find((item) => item.id === llmOptionId);
  if (option) {
    return llmOptionLabel(option);
  }
  return llmOptionId;
}

function renderOpenAiModelOptions(current: string): string {
  const trimmed = current.trim();
  let html = MCP_OPENAI_MODEL_OPTIONS.map((item) => {
    const selected = item.id === trimmed;
    return `<option value="${escapeHtml(item.id)}" ${selected ? "selected" : ""}>${escapeHtml(t(item.labelKey))}</option>`;
  }).join("");
  if (trimmed && !MCP_OPENAI_MODEL_OPTIONS.some((item) => item.id === trimmed)) {
    html += `<option value="${escapeHtml(trimmed)}" selected>${escapeHtml(trimmed)}</option>`;
  }
  return html;
}

function llmOptionLabel(option: McpAgentLlmOption): string {
  if (option.kind === "openai" || option.id === "openai") {
    return t("tools.mcpVoiceConsole.llmOpenai");
  }
  const slug = option.id.startsWith("local:") ? option.id.slice("local:".length) : "";
  const nameKey = LOCAL_LLM_NAME_KEYS[slug];
  const modelName = nameKey ? t(nameKey) : option.label.replace(/^Local · /, "");
  const base = t("tools.mcpVoiceConsole.llmLocal", { model: modelName });
  if (option.mcpAgentCapable === false) {
    return `${base} — ${t("tools.mcpVoiceConsole.llmNotForMcp")}`;
  }
  return base;
}

function firstMcpCapableLlmId(options: McpAgentLlmOption[]): string | null {
  const capable = options.find((option) => !isLlmOptionDisabled(option));
  return capable?.id ?? null;
}

function isMcpLlmRunnable(optionId: string, options: McpAgentLlmOption[]): boolean {
  const option = options.find((item) => item.id === optionId);
  return option ? !isLlmOptionDisabled(option) : false;
}

function fieldLabel(key: MessageKey): string {
  return escapeHtml(t(key));
}

function sidebarIconButton(
  attr: string,
  labelKey: Parameters<typeof t>[0],
  iconHtml: string,
  disabled = false,
): string {
  const label = t(labelKey);
  return `<button type="button" class="icon-btn" ${attr} title="${escapeHtml(label)}" aria-label="${escapeHtml(label)}"${disabled ? " disabled" : ""}>${iconHtml}</button>`;
}

function renderSidebarBody(args: {
  tab: SidebarTab;
  servers: McpServerListItem[];
  chats: McpChatSummary[];
  selectedChatId: string | null;
  selectedServerId: string | null;
  running: boolean;
}): string {
  const tabs = `
    <div class="mcp-console-tabs" role="tablist">
      <button type="button" class="mcp-console-tab${args.tab === "servers" ? " mcp-console-tab--active" : ""}" data-tab="servers">${escapeHtml(t("tools.mcpVoiceConsole.tabServers"))}</button>
      <button type="button" class="mcp-console-tab${args.tab === "chats" ? " mcp-console-tab--active" : ""}" data-tab="chats">${escapeHtml(t("tools.mcpVoiceConsole.tabChats"))}</button>
    </div>`;

  if (args.tab === "chats") {
    const rows =
      args.chats.length === 0
        ? `<li class="muted">${escapeHtml(t("tools.mcpVoiceConsole.chatsEmpty"))}</li>`
        : args.chats
            .map(
              (chat) => `
          <li class="mcp-console-chat-row${chat.id === args.selectedChatId ? " mcp-console-chat-row--selected" : ""}">
            <button type="button" class="mcp-console-chat-main" data-chat-id="${escapeHtml(chat.id)}" ${args.running ? "disabled" : ""}>
              <span class="mcp-console-chat-title">${escapeHtml(chat.title.trim() || t("tools.mcpVoiceConsole.newChatTitle"))}</span>
            </button>
          </li>`,
            )
            .join("");
    return `${tabs}<ul class="mcp-console-chats">${rows}</ul>
      <div class="mcp-console-sidebar-foot mcp-console-sidebar-actions">
        ${sidebarIconButton("data-new-chat", "tools.mcpVoiceConsole.newChat", iconPlus(), args.running)}
        ${sidebarIconButton("data-delete-chat", "tools.mcpVoiceConsole.deleteChat", iconTrash(), !args.selectedChatId || args.running)}
      </div>`;
  }

  const rows =
    args.servers.length === 0
      ? `<li class="muted">${escapeHtml(t("tools.mcpVoiceConsole.emptyServers"))}</li>`
      : args.servers
          .map(
            (server) => {
              const toolsLabel = t("tools.mcpVoiceConsole.serverTools", {
                count: String(server.toolCount),
              });
              return `
        <li class="mcp-console-server-row${server.id === args.selectedServerId ? " mcp-console-server-row--selected" : ""}">
          <button type="button" class="mcp-console-server-main" data-open-server="${escapeHtml(server.id)}">
            <span class="mcp-console-server-name">${escapeHtml(server.name)}</span>
            <span class="mcp-console-server-badge ${serverToolBadgeClass(server)}" title="${escapeHtml(toolsLabel)}" aria-label="${escapeHtml(toolsLabel)}">${escapeHtml(String(server.toolCount))}</span>
          </button>
          ${
            server.statusMessage && !mcpServerIsConnected(server)
              ? `<p class="mcp-console-server-error muted">${escapeHtml(mcpConsoleError(server.statusMessage))}</p>`
              : ""
          }
        </li>`;
            },
          )
          .join("");

  const deleteDisabled = !args.selectedServerId;
  return `${tabs}
    <ul class="mcp-console-servers">${rows}</ul>
    <div class="mcp-console-sidebar-foot mcp-console-sidebar-actions">
      ${sidebarIconButton("data-add-server", "tools.mcpVoiceConsole.addServer", iconPlus())}
      ${sidebarIconButton("data-delete-server", "tools.mcpVoiceConsole.deleteServer", iconTrash(), deleteDisabled)}
    </div>`;
}

type RunPhase = "idle" | "starting" | "running" | "stopping";

function renderRunStatus(phase: RunPhase): string {
  if (phase === "idle") {
    return "";
  }
  if (phase === "starting") {
    return `<p class="mcp-console-running mcp-console-running--starting muted">${escapeHtml(t("tools.mcpVoiceConsole.starting"))}</p>`;
  }
  if (phase === "stopping") {
    const label = `${t("tools.mcpVoiceConsole.stopping")} ${t("tools.mcpVoiceConsole.stoppingHint")}`;
    return `<p class="mcp-console-running mcp-console-running--stopping">${escapeHtml(label)}</p>`;
  }
  return `<p class="mcp-console-running muted">${escapeHtml(t("tools.mcpVoiceConsole.running"))}</p>`;
}

function renderFeed(feed: FeedItem[], runPhase: RunPhase): string {
  if (feed.length === 0) {
    return `<p class="mcp-console-feed-empty muted">${escapeHtml(t("tools.mcpVoiceConsole.feedEmpty"))}</p>`;
  }
  return feed
    .map((item) => {
      if (item.kind === "user") {
        return `<div class="mcp-console-feed-user">${escapeHtml(formatFeedText(item.text))}</div>`;
      }
      if (item.kind === "text") {
        return `<div class="mcp-console-feed-text">${escapeHtml(formatFeedText(item.text))}</div>`;
      }
      if (item.kind === "reasoning") {
        return `<div class="mcp-console-feed-reasoning muted">${escapeHtml(formatFeedText(item.text))}</div>`;
      }
      const tone = resolveToolFeedTone(item.tool, item.result, item.ok, item.tone);
      const failed = tone === "error";
      const info = tone === "info";
      const resultLabel = info
        ? t("tools.mcpVoiceConsole.feedToolAdvice")
        : t("tools.mcpVoiceConsole.feedToolResult");
      const displayResult =
        item.result && info
          ? formatInfoToolResultBody(item.tool, item.result)
          : (item.result ?? "");
      const argsBlock = item.args
        ? `<div class="mcp-console-tool-block">
            <div class="mcp-console-tool-block-label muted">${escapeHtml(t("tools.mcpVoiceConsole.feedToolParams"))}</div>
            <pre class="mcp-console-tool-pre">${escapeHtml(item.args)}</pre>
          </div>`
        : "";
      const resultBlock = item.result
        ? `<div class="mcp-console-tool-block">
            <div class="mcp-console-tool-block-label muted">${escapeHtml(resultLabel)}</div>
            <pre class="mcp-console-tool-pre${failed ? " mcp-console-tool-pre--error" : info ? " mcp-console-tool-pre--info" : ""}">${escapeHtml(displayResult)}</pre>
          </div>`
        : "";
      return `<details class="mcp-console-tool-card${failed ? " mcp-console-tool-card--error" : info ? " mcp-console-tool-card--info" : ""}"${failed ? " open" : ""}>
        <summary class="mcp-console-tool-summary">
          <span class="mcp-console-tool-summary-name">${escapeHtml(item.tool)}</span>
          <span class="muted"> · ${escapeHtml(item.serverName)}</span>
        </summary>
        ${argsBlock}
        ${resultBlock}
      </details>`;
    })
    .join("")
    .concat(renderRunStatus(runPhase));
}

function renderMcpHeavyLlmWarning(selectedLlm: string): string {
  if (selectedLlm === "local:gpt_oss_20b") {
    return `<div class="llm-heavy-warning" role="alert">${escapeHtml(
      t("settings.llmHeavyWarningCpuOnly", { model: t("settings.llmModelNameGptOss20b") }),
    )}</div>`;
  }
  if (selectedLlm === "local:qwen36_35b_a3b") {
    return `<div class="llm-heavy-warning" role="alert">${escapeHtml(
      t("settings.llmHeavyWarningLarge", {
        model: t("settings.llmModelNameQwen36_35bA3b"),
        size: "~22.3 GB",
      }),
    )}</div>`;
  }
  return "";
}

function renderLlmOptions(options: McpAgentLlmOption[], selected: string): string {
  const runnableSelected = isMcpLlmRunnable(selected, options) ? selected : (firstMcpCapableLlmId(options) ?? selected);
  return options
    .map((opt) => {
      const disabled = isLlmOptionDisabled(opt);
      const isSelected = opt.id === runnableSelected;
      return `<option value="${escapeHtml(opt.id)}" ${isSelected ? "selected" : ""}${disabled ? " disabled" : ""}>${escapeHtml(llmOptionLabel(opt))}</option>`;
    })
    .join("");
}

const SERVER_SETUP_GUIDE_KEYS: Record<string, MessageKey> = {
  blender: "tools.mcpVoiceConsole.serverSetup.blender",
  genericStdio: "tools.mcpVoiceConsole.serverSetup.genericStdio",
  genericHttp: "tools.mcpVoiceConsole.serverSetup.genericHttp",
  generic: "tools.mcpVoiceConsole.serverSetup.generic",
};

function serverSetupBodyKey(guideId: string): MessageKey {
  return SERVER_SETUP_GUIDE_KEYS[guideId] ?? SERVER_SETUP_GUIDE_KEYS.generic;
}

function renderServerSetupPanel(guideId: string, jsonImportMode: boolean): string {
  if (jsonImportMode) {
    return `<details class="mcp-console-server-setup" open>
      <summary class="mcp-console-server-setup-summary">${escapeHtml(t("tools.mcpVoiceConsole.serverSetupTitle"))}</summary>
      <p class="mcp-console-server-setup-body muted">${escapeHtml(t("tools.mcpVoiceConsole.serverSetupImportHint"))}</p>
    </details>`;
  }
  const body = t(serverSetupBodyKey(guideId));
  return `<details class="mcp-console-server-setup" open>
    <summary class="mcp-console-server-setup-summary">${escapeHtml(t("tools.mcpVoiceConsole.serverSetupTitle"))}</summary>
    <pre class="mcp-console-server-setup-body">${escapeHtml(body)}</pre>
  </details>`;
}

function renderServerFormFields(draft: ServerConfigInput): string {
  const isStdio = draft.transport === "stdio";
  const isRemote = draft.transport === "http" || draft.transport === "sse";
  return `
    <div class="mcp-console-form-stack">
      <label class="field-row"><span>${fieldLabel("tools.mcpVoiceConsole.fieldName")}</span>
        <input type="text" data-field-name value="${escapeHtml(draft.name)}" autocomplete="off" />
      </label>
      <label class="field-row"><span>${fieldLabel("tools.mcpVoiceConsole.fieldTransport")}</span>
        <select data-field-transport>
          <option value="stdio" ${draft.transport === "stdio" ? "selected" : ""}>${fieldLabel("tools.mcpVoiceConsole.transportStdio")}</option>
          <option value="http" ${draft.transport === "http" ? "selected" : ""}>${fieldLabel("tools.mcpVoiceConsole.transportHttp")}</option>
          <option value="sse" ${draft.transport === "sse" ? "selected" : ""}>${fieldLabel("tools.mcpVoiceConsole.transportSse")}</option>
        </select>
      </label>
      <div class="mcp-console-transport-section" data-transport-section="stdio"${isStdio ? "" : " hidden"}>
        <label class="field-row"><span>${fieldLabel("tools.mcpVoiceConsole.fieldCommand")}</span>
          <input type="text" data-field-command value="${escapeHtml(draft.command ?? "")}" autocomplete="off" />
        </label>
        <label class="field-row"><span>${fieldLabel("tools.mcpVoiceConsole.fieldArgs")}</span>
          <textarea data-field-args rows="3" placeholder="one argument per line">${escapeHtml(draft.args.join("\n"))}</textarea>
        </label>
        <label class="field-row"><span>${fieldLabel("tools.mcpVoiceConsole.fieldCwd")}</span>
          <input type="text" data-field-cwd value="${escapeHtml(draft.cwd ?? "")}" autocomplete="off" />
        </label>
      </div>
      <div class="mcp-console-transport-section" data-transport-section="remote"${isRemote ? "" : " hidden"}>
        <label class="field-row"><span>${fieldLabel("tools.mcpVoiceConsole.fieldUrl")}</span>
          <input type="text" data-field-url value="${escapeHtml(draft.url ?? "")}" autocomplete="off" />
        </label>
      </div>
      <label class="field-row mcp-console-server-toggle">
        <span>${fieldLabel("tools.mcpVoiceConsole.fieldEnabled")}</span>
        <input type="checkbox" data-field-enabled ${draft.enabled ? "checked" : ""} />
      </label>
    </div>`;
}

function renderServerModal(
  open: boolean,
  draft: ServerConfigInput | null,
  editingId: string | null,
  tab: ServerModalTab,
  jsonDraft: string,
  setupGuideId: string,
): string {
  if (!open || !draft) {
    return "";
  }
  const isEdit = Boolean(editingId);
  const jsonImportMode = !isEdit && tab === "json";
  const wide = jsonImportMode || isEdit || tab === "form";
  const tabs = isEdit
    ? ""
    : `<div class="mcp-console-form-tabs" role="tablist">
          <button type="button" class="mcp-console-tab${tab === "form" ? " mcp-console-tab--active" : ""}" data-form-tab="form">${escapeHtml(t("tools.mcpVoiceConsole.formTabForm"))}</button>
          <button type="button" class="mcp-console-tab${tab === "json" ? " mcp-console-tab--active" : ""}" data-form-tab="json">${escapeHtml(t("tools.mcpVoiceConsole.formTabJson"))}</button>
        </div>`;
  const body =
    !isEdit && tab === "json"
      ? `<p class="mcp-console-json-hint muted">${escapeHtml(t("tools.mcpVoiceConsole.jsonHint"))}</p>
         <textarea class="mcp-console-json-editor" data-server-json spellcheck="false">${escapeHtml(jsonDraft)}</textarea>`
      : renderServerFormFields(draft);
  return `
    <div class="confirm-overlay" data-server-modal>
      <div class="confirm-dialog mcp-console-modal${wide ? " mcp-console-modal--wide" : ""}" role="dialog" aria-modal="true">
        <h2 class="confirm-dialog-title">${escapeHtml(isEdit ? t("tools.mcpVoiceConsole.editServer") : t("tools.mcpVoiceConsole.addServer"))}</h2>
        ${tabs}
        ${renderServerSetupPanel(setupGuideId, jsonImportMode)}
        ${body}
        <div class="confirm-dialog-actions">
          <button type="button" class="btn btn-ghost" data-close-modal>${escapeHtml(t("tools.mcpVoiceConsole.cancel"))}</button>
          <button type="button" class="btn btn-primary" data-save-server>${escapeHtml(t("tools.mcpVoiceConsole.save"))}</button>
        </div>
      </div>
    </div>`;
}

function normalizeToolArgText(value: string): string {
  if (value.includes("\\n") && !value.includes("\n")) {
    return value.replace(/\\n/g, "\n").replace(/\\t/g, "\t").replace(/\\"/g, '"');
  }
  return value;
}

function formatFeedText(text: string): string {
  return text
    .replace(/([^\d\n])(\d+\.)\s/g, "$1\n$2 ")
    .replace(/\n{3,}/g, "\n\n")
    .trim();
}

function isGenerate3dUnavailableResult(tool: string, result: string): boolean {
  if (tool !== "generate_3d") {
    return false;
  }
  const text = result.toLowerCase();
  return (
    text.includes("no 3d generator is enabled") ||
    text.includes("hunyuan3d is not enabled") ||
    text.includes("hyper3d is not enabled")
  );
}

function resolveToolFeedTone(
  tool: string,
  result: string | undefined,
  ok: boolean | undefined,
  feedTone: ToolResultFeedTone | undefined,
): ToolResultFeedTone {
  if (feedTone) {
    return feedTone;
  }
  if (ok === true) {
    return "success";
  }
  if (result && isGenerate3dUnavailableResult(tool, result)) {
    return "info";
  }
  if (ok === false) {
    return "error";
  }
  return "success";
}

function formatInfoToolResultBody(tool: string, result: string): string {
  if (!isGenerate3dUnavailableResult(tool, result)) {
    return result.replace(/^Error:\s*/i, "").trim();
  }
  const body = result.replace(/^Error:\s*/i, "").trim();
  const lead = t("tools.mcpVoiceConsole.generate3dUnavailableLead");
  return `${lead}\n\n${body}`;
}

function simplifyToolResultText(text: string): string {
  const trimmed = text.trim();
  const prefix = "Error executing code:";
  if (trimmed.startsWith(prefix)) {
    const jsonStart = trimmed.indexOf("{");
    if (jsonStart > 0) {
      try {
        const inner = JSON.parse(trimmed.slice(jsonStart)) as {
          exception_type?: string;
          message?: string;
        };
        if (inner.message) {
          const kind = inner.exception_type ?? "Error";
          return `${kind}: ${inner.message}`;
        }
      } catch {
        // keep full text
      }
    }
  }
  return trimmed;
}

function formatToolResultBody(content: unknown): string {
  if (content === null || content === undefined) {
    return "";
  }
  if (typeof content === "string") {
    return simplifyToolResultText(content);
  }
  if (typeof content === "object" && !Array.isArray(content)) {
    const record = content as Record<string, unknown>;
    if (typeof record.error === "string") {
      return mcpConsoleError(record.error);
    }
    if (Array.isArray(record.content)) {
      const parts = record.content
        .map((part) => {
          if (part && typeof part === "object" && "text" in part) {
            const text = (part as { text?: string }).text;
            return typeof text === "string" ? simplifyToolResultText(text) : "";
          }
          return "";
        })
        .filter(Boolean);
      if (parts.length > 0) {
        return parts.join("\n\n");
      }
    }
    const structured = record.structuredContent;
    if (structured && typeof structured === "object" && "result" in structured) {
      const result = (structured as { result?: unknown }).result;
      if (typeof result === "string") {
        return simplifyToolResultText(result);
      }
    }
  }
  return JSON.stringify(content, null, 2);
}

function formatConfirmArgsBody(args: unknown): string {
  if (args === null || args === undefined) {
    return "";
  }
  if (typeof args === "string") {
    try {
      return formatConfirmArgsBody(JSON.parse(args) as unknown);
    } catch {
      return normalizeToolArgText(args);
    }
  }
  if (typeof args !== "object" || Array.isArray(args)) {
    return JSON.stringify(args, null, 2);
  }
  const record = args as Record<string, unknown>;
  const skipKeys = new Set(["user_prompt", "prompt", "userPrompt"]);
  const code = record.code ?? record.script ?? record.source;
  if (typeof code === "string") {
    return normalizeToolArgText(code);
  }
  const entries = Object.entries(record).filter(([key]) => !skipKeys.has(key));
  if (entries.length === 0) {
    return "";
  }
  if (entries.length === 1 && typeof entries[0][1] === "string") {
    return normalizeToolArgText(entries[0][1]);
  }
  return entries
    .map(([key, value]) => {
      if (typeof value === "string") {
        return `${key}: ${normalizeToolArgText(value)}`;
      }
      return `${key}: ${JSON.stringify(value)}`;
    })
    .join("\n\n");
}

function renderConfirm(confirm: ConfirmState | null): string {
  if (!confirm) {
    return "";
  }
  const body = formatConfirmArgsBody(confirm.args);
  const detail = body
    ? `<pre class="mcp-console-confirm-body">${escapeHtml(body)}</pre>`
    : `<p class="mcp-console-confirm-empty muted">${escapeHtml(t("tools.mcpVoiceConsole.confirmNoArgs"))}</p>`;
  return `
    <div class="confirm-overlay" data-confirm-modal>
      <div class="confirm-dialog mcp-console-confirm-dialog" role="dialog" aria-modal="true">
        <h2 class="confirm-dialog-title">${escapeHtml(t("tools.mcpVoiceConsole.confirmTitle"))}</h2>
        <p class="mcp-console-confirm-summary">
          <span class="mcp-console-confirm-tool">${escapeHtml(confirm.tool)}</span>
          <span class="muted"> · ${escapeHtml(confirm.serverName)}</span>
        </p>
        ${detail}
        <div class="confirm-dialog-actions">
          <button type="button" class="btn btn-ghost" data-confirm-deny>${escapeHtml(t("tools.mcpVoiceConsole.confirmDeny"))}</button>
          <button type="button" class="btn btn-primary" data-confirm-allow>${escapeHtml(t("tools.mcpVoiceConsole.confirmAllow"))}</button>
        </div>
      </div>
    </div>`;
}

function renderSettingsModal(
  open: boolean,
  settings: McpConsoleSettings | null,
  llmOptionId: string,
  llmOptions: McpAgentLlmOption[],
  usingModelDefaults: boolean,
  recommended: McpAgentRecommendedProfile | null,
): string {
  if (!open || !settings) {
    return "";
  }
  const steps = clampAgentSteps(settings.maxSteps);
  const openaiField =
    llmOptionId === "openai"
      ? `<label class="field-row mcp-console-agent-field">
          <span>${fieldLabel("tools.mcpVoiceConsole.settingsOpenaiModel")}</span>
          <select data-settings-openai-model>${renderOpenAiModelOptions(settings.openaiModel)}</select>
        </label>`
      : "";
  const defaultsHint = usingModelDefaults
    ? `<p class="mcp-console-settings-hint muted">${escapeHtml(t("tools.mcpVoiceConsole.settingsModelDefaults"))}</p>`
    : "";
  const profileLine = t("tools.mcpVoiceConsole.settingsProfileFor", {
    model: llmProfileDisplayName(llmOptionId, llmOptions),
  });
  const resetDisabled = !recommended;
  return `
    <div class="confirm-overlay" data-settings-modal>
      <div class="confirm-dialog mcp-console-modal mcp-console-modal--wide mcp-console-agent-settings" role="dialog" aria-modal="true">
        <h2 class="confirm-dialog-title">${escapeHtml(t("tools.mcpVoiceConsole.settings"))}</h2>
        <p class="mcp-console-settings-profile muted">${escapeHtml(profileLine)}</p>
        ${defaultsHint}
        <div class="mcp-console-agent-settings-body">
          <label class="field segmentation-slider-field mcp-console-agent-field">
            <div class="segmentation-slider-header">
              <span>${fieldLabel("tools.mcpVoiceConsole.settingsMaxSteps")}</span>
              <span class="segmentation-slider-value" data-settings-steps-value>${escapeHtml(String(steps))}</span>
            </div>
            <input
              type="range"
              class="segmentation-slider"
              data-settings-steps
              min="${MCP_AGENT_STEPS_MIN}"
              max="${MCP_AGENT_STEPS_MAX}"
              step="1"
              value="${steps}"
            />
            <div class="segmentation-slider-bounds" aria-hidden="true">
              <span>${MCP_AGENT_STEPS_MIN}</span>
              <span>${MCP_AGENT_STEPS_MAX}</span>
            </div>
            <span class="field-hint">${escapeHtml(t("tools.mcpVoiceConsole.settingsStepsHint"))}</span>
          </label>
          ${openaiField}
          <div class="mcp-console-agent-prompt-field">
            <div class="mcp-console-agent-prompt-head">
              <span>${fieldLabel("tools.mcpVoiceConsole.settingsSystemPrompt")}</span>
              <button type="button" class="btn btn-ghost btn-compact" data-reset-agent-defaults ${resetDisabled ? "disabled" : ""}>${escapeHtml(t("tools.mcpVoiceConsole.settingsResetRecommended"))}</button>
            </div>
            <textarea rows="8" data-settings-prompt class="mcp-console-agent-prompt">${escapeHtml(settings.systemPrompt)}</textarea>
            <span class="field-hint">${escapeHtml(t("tools.mcpVoiceConsole.settingsPromptHint"))}</span>
          </div>
        </div>
        <div class="confirm-dialog-actions">
          <button type="button" class="btn btn-ghost" data-close-settings>${escapeHtml(t("tools.mcpVoiceConsole.cancel"))}</button>
          <button type="button" class="btn btn-primary" data-save-settings>${escapeHtml(t("tools.mcpVoiceConsole.save"))}</button>
        </div>
      </div>
    </div>`;
}

function defaultDraft(): ServerConfigInput {
  return {
    name: "",
    transport: "stdio",
    command: "npx",
    args: [],
    env: [],
    cwd: null,
    url: null,
    headers: [],
    enabled: true,
    confirmMode: "auto",
    disabledTools: [],
  };
}

function serverListItemToDraft(server: McpServerListItem): ServerConfigInput {
  return {
    name: server.name,
    transport: server.transport,
    command: server.command ?? null,
    args: server.args,
    env: server.envKeys.map((key) => ({ key, value: null })),
    cwd: server.cwd ?? null,
    url: server.url ?? null,
    headers: server.headerKeys.map((key) => ({ key, value: null })),
    enabled: server.enabled,
    confirmMode: server.confirmMode,
    disabledTools: server.disabledTools,
  };
}

function normalizedMcpServerStatus(status: McpServerListItem["status"]): McpServerStatus {
  const value = String(status ?? "").toLowerCase();
  if (value === "connected" || value === "connecting" || value === "error" || value === "off") {
    return value;
  }
  return "error";
}

function mcpServerIsConnected(server: McpServerListItem): boolean {
  return server.enabled && normalizedMcpServerStatus(server.status) === "connected";
}

function serverToolBadgeClass(server: McpServerListItem): string {
  if (!server.enabled) {
    return "mcp-console-server-badge--off";
  }
  // Green only when MCP is up and tools are available (Blender add-on running).
  if (mcpServerIsConnected(server) && server.toolCount > 0) {
    return "mcp-console-server-badge--ok";
  }
  return "mcp-console-server-badge--bad";
}

function syncTaskTextareaHeight(textarea: HTMLTextAreaElement): void {
  const styles = getComputedStyle(textarea);
  const min = Number.parseFloat(styles.minHeight) || 40;
  const maxRaw = styles.maxHeight;
  const max =
    maxRaw === "none" ? Number.POSITIVE_INFINITY : Number.parseFloat(maxRaw) || 320;
  textarea.style.height = "0px";
  const scroll = textarea.scrollHeight;
  const height = Math.min(Math.max(scroll, min), max);
  textarea.style.height = `${height}px`;
  textarea.style.overflowY = scroll > max ? "auto" : "hidden";
}

export function createMcpVoiceConsoleController(root: HTMLElement): { dispose: () => void } {
  let servers: McpServerListItem[] = [];
  let chats: McpChatSummary[] = [];
  let llmOptions: McpAgentLlmOption[] = [];
  let settings: McpConsoleSettings | null = null;
  let recommendedProfile: McpAgentRecommendedProfile | null = null;
  let settingsUsingModelDefaults = true;
  let sidebarTab: SidebarTab = "chats";
  let sidebarCollapsed = loadToolBrowserSidebarCollapsed(TOOL_ID);
  let feed: FeedItem[] = [];
  let runPhase: RunPhase = "idle";
  const isRunBusy = (): boolean => runPhase !== "idle";
  const requestStopRun = (): void => {
    if (runPhase === "stopping" || !isRunBusy()) {
      return;
    }
    runPhase = "stopping";
    paint();
    void abortMcpRun().catch(async () => {
      try {
        runPhase = (await isMcpRunActive()) ? "stopping" : "idle";
      } catch {
        runPhase = "idle";
      }
      paint();
    });
  };
  let taskText = "";
  let selectedLlm = "openai";
  let activeChatId: string | null = null;
  let selectedServerId: string | null = null;
  let serverModalOpen = false;
  let serverSetupGuideId = "generic";
  let serverFormTab: ServerModalTab = "form";
  let serverJsonDraft = DEFAULT_SERVER_JSON;
  let editingServerId: string | null = null;
  let draft: ServerConfigInput | null = null;
  let confirm: ConfirmState | null = null;
  let settingsOpen = false;
  const unlistens: UnlistenFn[] = [];
  let taskRef: HTMLTextAreaElement | null = null;

  const refreshServers = async (): Promise<void> => {
    servers = await listMcpServers();
    if (selectedServerId && !servers.some((item) => item.id === selectedServerId)) {
      selectedServerId = null;
    }
    paint();
  };

  const refreshChats = async (): Promise<void> => {
    chats = await listMcpChats();
    paint();
  };

  const parseFeedFromStorage = (raw: unknown): FeedItem[] => {
    if (!Array.isArray(raw)) {
      return [];
    }
    const out: FeedItem[] = [];
    for (const item of raw) {
      if (!item || typeof item !== "object") {
        continue;
      }
      const record = item as Record<string, unknown>;
      const kind = record.kind;
      if (kind === "user" && typeof record.text === "string") {
        out.push({ kind: "user", text: record.text });
      } else if (kind === "text" && typeof record.text === "string") {
        out.push({ kind: "text", text: record.text });
      } else if (kind === "reasoning" && typeof record.text === "string") {
        out.push({ kind: "reasoning", text: record.text });
      } else if (
        kind === "tool" &&
        typeof record.id === "string" &&
        typeof record.tool === "string"
      ) {
        out.push({
          kind: "tool",
          id: record.id,
          serverName: String(record.serverName ?? ""),
          tool: record.tool,
          args: String(record.args ?? ""),
          result: typeof record.result === "string" ? record.result : undefined,
          ok: typeof record.ok === "boolean" ? record.ok : undefined,
          tone:
            record.tone === "success" ||
            record.tone === "error" ||
            record.tone === "info"
              ? record.tone
              : undefined,
        });
      }
    }
    return out;
  };

  const persistActiveChatFeed = async (): Promise<void> => {
    if (!activeChatId) {
      return;
    }
    await saveMcpChatFeed(activeChatId, feed);
    await refreshChats();
  };

  const loadChat = async (chatId: string): Promise<void> => {
    const detail = await getMcpChat(chatId);
    activeChatId = detail.id;
    selectedLlm = detail.llmOptionId;
    if (!isMcpLlmRunnable(selectedLlm, llmOptions)) {
      const fallback = firstMcpCapableLlmId(llmOptions);
      if (fallback) {
        selectedLlm = fallback;
      }
    }
    feed = parseFeedFromStorage(detail.feed);
    taskText = "";
    paint();
  };

  const ensureActiveChat = async (): Promise<string> => {
    if (activeChatId && chats.some((chat) => chat.id === activeChatId)) {
      return activeChatId;
    }
    const created = await createMcpChat(
      t("tools.mcpVoiceConsole.newChatTitle"),
      selectedLlm,
    );
    chats = await listMcpChats();
    activeChatId = created.id;
    feed = [];
    return created.id;
  };

  const scrollFeedToBottom = (): void => {
    requestAnimationFrame(() => {
      const feedEl = root.querySelector<HTMLElement>(".mcp-console-feed");
      if (feedEl) {
        feedEl.scrollTop = feedEl.scrollHeight;
      }
    });
  };

  const paint = (): void => {
    const sidebarBody = renderSidebarBody({
      tab: sidebarTab,
      servers,
      chats,
      selectedChatId: activeChatId,
      selectedServerId,
      running: isRunBusy(),
    });
    const running = isRunBusy();
    const stopping = runPhase === "stopping";
    const toggleTitle = stopping
      ? t("tools.mcpVoiceConsole.stopping")
      : running
        ? t("tools.mcpVoiceConsole.stop")
        : t("tools.mcpVoiceConsole.run");
    root.innerHTML = `
      <main class="${toolBrowserShellClass(sidebarCollapsed)} mcp-console-tool">
        ${renderToolBrowserSidebar(sidebarLabels(), sidebarCollapsed, sidebarBody)}
        <div class="voice-files-main mcp-console-main">
          <header class="mcp-console-main-head">
            <button type="button" class="btn btn-ghost btn-compact" data-open-settings>${escapeHtml(t("tools.mcpVoiceConsole.settings"))}</button>
          </header>
          <section class="mcp-console-feed" aria-live="polite">${renderFeed(feed, runPhase)}</section>
          <section class="mcp-console-input-panel">
            <div class="mcp-console-composer">
              <select
                class="mcp-console-llm-select"
                data-llm-select
                aria-label="${escapeHtml(t("tools.mcpVoiceConsole.llmLabel"))}"
                ${running ? "disabled" : ""}
              >${renderLlmOptions(llmOptions, selectedLlm)}</select>
              ${renderMcpHeavyLlmWarning(selectedLlm)}
              <div class="mcp-console-composer-row">
                <textarea
                  data-task-input
                  rows="1"
                  aria-label="${escapeHtml(t("tools.mcpVoiceConsole.taskLabel"))}"
                  ${running ? "disabled" : ""}
                >${escapeHtml(taskText)}</textarea>
                <button
                  type="button"
                  class="icon-btn mcp-console-run-toggle${running ? " mcp-console-run-toggle--stop" : ""}${stopping ? " mcp-console-run-toggle--stopping" : ""}"
                  data-run-toggle
                  title="${escapeHtml(toggleTitle)}"
                  aria-label="${escapeHtml(toggleTitle)}"
                  ${stopping ? "disabled" : ""}
                >${running ? iconStop() : iconSend()}</button>
              </div>
            </div>
          </section>
        </div>
        ${renderServerModal(serverModalOpen, draft, editingServerId, serverFormTab, serverJsonDraft, serverSetupGuideId)}
        ${renderConfirm(confirm)}
        ${renderSettingsModal(settingsOpen, settings, selectedLlm, llmOptions, settingsUsingModelDefaults, recommendedProfile)}
      </main>`;
    bind();
    taskRef = root.querySelector<HTMLTextAreaElement>("[data-task-input]");
    if (taskRef) {
      syncTaskTextareaHeight(taskRef);
      if (!settingsOpen && !serverModalOpen && !confirm) {
        taskRef.focus();
      }
    }
    scrollFeedToBottom();
  };

  const syncServerDraftFromForm = (): void => {
    if (!draft) {
      return;
    }
    draft = {
      ...draft,
      name: root.querySelector<HTMLInputElement>("[data-field-name]")?.value.trim() ?? "",
      transport:
        (root.querySelector<HTMLSelectElement>("[data-field-transport]")?.value as
          | ServerConfigInput["transport"]
          | undefined) ?? draft.transport,
      command:
        root.querySelector<HTMLInputElement>("[data-field-command]")?.value.trim() || null,
      args: (root.querySelector<HTMLTextAreaElement>("[data-field-args]")?.value ?? "")
        .split(/\r?\n/)
        .map((line) => line.trim())
        .filter(Boolean),
      cwd: root.querySelector<HTMLInputElement>("[data-field-cwd]")?.value.trim() || null,
      url: root.querySelector<HTMLInputElement>("[data-field-url]")?.value.trim() || null,
      enabled:
        root.querySelector<HTMLInputElement>("[data-field-enabled]")?.checked ?? draft.enabled,
    };
  };

  const scheduleServerSetupGuideRefresh = (): void => {
    if (!draft) {
      return;
    }
    void resolveMcpServerSetupGuide(draft)
      .then((result) => {
        if (serverSetupGuideId !== result.guideId) {
          serverSetupGuideId = result.guideId;
          if (serverModalOpen) {
            paint();
          }
        }
      })
      .catch(() => {
        if (serverSetupGuideId !== "generic") {
          serverSetupGuideId = "generic";
          if (serverModalOpen) {
            paint();
          }
        }
      });
  };

  const bind = (): void => {
    root.querySelector("[data-toggle-sidebar]")?.addEventListener("click", () => {
      sidebarCollapsed = !sidebarCollapsed;
      saveToolBrowserSidebarCollapsed(TOOL_ID, sidebarCollapsed);
      paint();
    });
    root.querySelectorAll<HTMLButtonElement>("[data-tab]").forEach((button) => {
      button.addEventListener("click", () => {
        sidebarTab = button.dataset.tab === "chats" ? "chats" : "servers";
        paint();
      });
    });
    root.querySelector("[data-new-chat]")?.addEventListener("click", () => {
      if (isRunBusy()) {
        return;
      }
      void (async () => {
        const created = await createMcpChat(
          t("tools.mcpVoiceConsole.newChatTitle"),
          selectedLlm,
        );
        await refreshChats();
        await loadChat(created.id);
      })();
    });
    root.querySelector("[data-delete-chat]")?.addEventListener("click", () => {
      if (!activeChatId || isRunBusy()) {
        return;
      }
      void (async () => {
        const removed = activeChatId;
        await deleteMcpChat(removed);
        chats = await listMcpChats();
        if (chats.length === 0) {
          await ensureActiveChat();
        } else {
          await loadChat(chats[0]?.id ?? "");
        }
        await refreshChats();
      })();
    });
    root.querySelectorAll("[data-chat-id]").forEach((el) => {
      el.addEventListener("click", () => {
        if (isRunBusy()) {
          return;
        }
        const id = (el as HTMLElement).dataset.chatId;
        if (!id || id === activeChatId) {
          return;
        }
        void (async () => {
          await persistActiveChatFeed();
          await loadChat(id);
        })();
      });
    });
    root.querySelector("[data-add-server]")?.addEventListener("click", () => {
      editingServerId = null;
      draft = defaultDraft();
      serverFormTab = "form";
      serverJsonDraft = DEFAULT_SERVER_JSON;
      serverSetupGuideId = "generic";
      serverModalOpen = true;
      scheduleServerSetupGuideRefresh();
      paint();
    });
    root.querySelector("[data-delete-server]")?.addEventListener("click", () => {
      if (!selectedServerId) {
        return;
      }
      void deleteMcpServer(selectedServerId).then(refreshServers);
    });
    root.querySelector("[data-close-modal]")?.addEventListener("click", () => {
      serverModalOpen = false;
      paint();
    });
    root.querySelectorAll("[data-form-tab]").forEach((el) => {
      el.addEventListener("click", () => {
        const next = (el as HTMLElement).dataset.formTab;
        if (next === "json") {
          serverFormTab = "json";
        } else {
          serverFormTab = "form";
          scheduleServerSetupGuideRefresh();
        }
        paint();
      });
    });
    root.querySelector<HTMLTextAreaElement>("[data-server-json]")?.addEventListener("input", (event) => {
      serverJsonDraft = (event.target as HTMLTextAreaElement).value;
    });
    root.querySelector<HTMLSelectElement>("[data-field-transport]")?.addEventListener("change", (event) => {
      const value = (event.target as HTMLSelectElement).value as ServerConfigInput["transport"];
      if (draft) {
        draft = { ...draft, transport: value };
      }
      const stdio = root.querySelector<HTMLElement>('[data-transport-section="stdio"]');
      const remote = root.querySelector<HTMLElement>('[data-transport-section="remote"]');
      const isStdio = value === "stdio";
      stdio?.toggleAttribute("hidden", !isStdio);
      remote?.toggleAttribute("hidden", isStdio);
      scheduleServerSetupGuideRefresh();
    });
    root
      .querySelectorAll<HTMLElement>(
        "[data-field-name], [data-field-command], [data-field-args], [data-field-url], [data-field-cwd]",
      )
      .forEach((element) => {
        element.addEventListener("input", () => {
          syncServerDraftFromForm();
          scheduleServerSetupGuideRefresh();
        });
      });
    root.querySelector("[data-save-server]")?.addEventListener("click", () => {
      void saveServerFromModal();
    });
    root.querySelectorAll<HTMLButtonElement>("[data-open-server]").forEach((button) => {
      button.addEventListener("click", () => {
        const id = button.dataset.openServer;
        const server = servers.find((item) => item.id === id);
        if (!server) {
          return;
        }
        selectedServerId = server.id;
        editingServerId = server.id;
        draft = serverListItemToDraft(server);
        serverFormTab = "form";
        serverModalOpen = true;
        scheduleServerSetupGuideRefresh();
        paint();
      });
    });
    root.querySelector("[data-run-toggle]")?.addEventListener("click", () => {
      if (isRunBusy()) {
        requestStopRun();
      } else {
        void runTask();
      }
    });
    root.querySelector("[data-llm-select]")?.addEventListener("change", (event) => {
      const select = event.target as HTMLSelectElement;
      const nextId = select.value;
      if (!isMcpLlmRunnable(nextId, llmOptions)) {
        select.value = selectedLlm;
        return;
      }
      selectedLlm = nextId;
      void refreshAgentSettings();
    });
    root.querySelector("[data-task-input]")?.addEventListener("input", (event) => {
      const textarea = event.target as HTMLTextAreaElement;
      taskText = textarea.value;
      syncTaskTextareaHeight(textarea);
    });
    root.querySelector("[data-task-input]")?.addEventListener("keydown", (event) => {
      const keyEvent = event as KeyboardEvent;
      if (keyEvent.key !== "Enter" || keyEvent.shiftKey || keyEvent.isComposing) {
        return;
      }
      event.preventDefault();
      if (isRunBusy()) {
        return;
      }
      void runTask();
    });
    root.querySelector("[data-open-settings]")?.addEventListener("click", () => {
      void refreshAgentSettings().then(() => {
        settingsOpen = true;
        paint();
      });
    });
    root.querySelector("[data-close-settings]")?.addEventListener("click", () => {
      settingsOpen = false;
      paint();
    });
    root.querySelector("[data-save-settings]")?.addEventListener("click", () => {
      void saveSettingsFromModal();
    });
    root.querySelector<HTMLInputElement>("[data-settings-steps]")?.addEventListener("input", (event) => {
      const slider = event.target as HTMLInputElement;
      const valueEl = root.querySelector("[data-settings-steps-value]");
      if (valueEl) {
        valueEl.textContent = slider.value;
      }
    });
    root.querySelector("[data-reset-agent-defaults]")?.addEventListener("click", () => {
      if (!settings || !recommendedProfile) {
        return;
      }
      settings = {
        ...settings,
        maxSteps: recommendedProfile.maxSteps,
        openaiModel: recommendedProfile.openaiModel,
        systemPrompt: recommendedProfile.systemPrompt,
      };
      settingsUsingModelDefaults = true;
      paint();
    });
    root.querySelector("[data-confirm-allow]")?.addEventListener("click", () => {
      if (confirm) {
        void confirmMcpToolCall(confirm.id, true);
        confirm = null;
        paint();
      }
    });
    root.querySelector("[data-confirm-deny]")?.addEventListener("click", () => {
      if (confirm) {
        void confirmMcpToolCall(confirm.id, false);
        confirm = null;
        paint();
      }
    });
  };

  const saveServerFromModal = async (): Promise<void> => {
    if (!draft) {
      return;
    }
    if (!editingServerId && serverFormTab === "json") {
      const json =
        root.querySelector<HTMLTextAreaElement>("[data-server-json]")?.value ?? serverJsonDraft;
      await importMcpServers(json);
      serverModalOpen = false;
      await refreshServers();
      return;
    }
    draft = {
      ...draft,
      name: root.querySelector<HTMLInputElement>("[data-field-name]")?.value.trim() ?? "",
      transport: (root.querySelector<HTMLSelectElement>("[data-field-transport]")?.value ??
        "stdio") as ServerConfigInput["transport"],
      command: root.querySelector<HTMLInputElement>("[data-field-command]")?.value.trim() || null,
      args: (root.querySelector<HTMLTextAreaElement>("[data-field-args]")?.value ?? "")
        .split(/\r?\n/)
        .map((line) => line.trim())
        .filter(Boolean),
      cwd: root.querySelector<HTMLInputElement>("[data-field-cwd]")?.value.trim() || null,
      url: root.querySelector<HTMLInputElement>("[data-field-url]")?.value.trim() || null,
      enabled: root.querySelector<HTMLInputElement>("[data-field-enabled]")?.checked ?? true,
    };
    if (editingServerId) {
      await updateMcpServer(editingServerId, draft);
    } else {
      await addMcpServer(draft);
    }
    serverModalOpen = false;
    await refreshServers();
  };

  const appendEvent = (event: McpRunEvent): void => {
    if (!shouldShowRunEvent(event)) {
      if (event.type === "done") {
        runPhase = "idle";
        void persistActiveChatFeed();
        paint();
      }
      return;
    }
    const wasStarting = runPhase === "starting";
    if (runPhase === "starting" && event.type !== "done") {
      runPhase = "running";
    }
    if (event.type === "text") {
      if (isAgentInternalFeedText(event.delta)) {
        if (wasStarting) {
          paint();
        }
        return;
      }
      const last = feed[feed.length - 1];
      if (last?.kind === "text") {
        if (last.text === event.delta || event.delta === last.text) {
          if (wasStarting) {
            paint();
          }
          return;
        }
        last.text += event.delta;
        const nodes = root.querySelectorAll<HTMLElement>(".mcp-console-feed-text");
        const lastNode = nodes[nodes.length - 1];
        if (!wasStarting && lastNode) {
          lastNode.textContent = formatFeedText(last.text);
          const feedEl = root.querySelector<HTMLElement>(".mcp-console-feed");
          if (feedEl) {
            feedEl.scrollTop = feedEl.scrollHeight;
          }
          return;
        }
      } else {
        feed.push({ kind: "text", text: event.delta });
      }
    } else if (event.type === "reasoning") {
      const last = feed[feed.length - 1];
      if (last?.kind === "reasoning") {
        last.text += event.delta;
        const nodes = root.querySelectorAll<HTMLElement>(".mcp-console-feed-reasoning");
        const lastNode = nodes[nodes.length - 1];
        if (!wasStarting && lastNode) {
          lastNode.textContent = formatFeedText(last.text);
          const feedEl = root.querySelector<HTMLElement>(".mcp-console-feed");
          if (feedEl) {
            feedEl.scrollTop = feedEl.scrollHeight;
          }
          return;
        }
      } else {
        feed.push({ kind: "reasoning", text: event.delta });
      }
    } else if (event.type === "tool_call") {
      const serverName =
        servers.find((item) => item.id === event.server)?.name ??
        t("tools.mcpVoiceConsole.unknownServer");
      feed.push({
        kind: "tool",
        id: event.id,
        serverName,
        tool: event.tool,
        args: formatConfirmArgsBody(event.args),
      });
    } else if (event.type === "tool_result") {
      const card = feed.find((item) => item.kind === "tool" && item.id === event.id);
      if (card && card.kind === "tool") {
        card.result = formatToolResultBody(event.content);
        card.ok = event.ok;
        card.tone = event.feed_tone ?? resolveToolFeedTone(
          card.tool,
          card.result,
          event.ok,
          undefined,
        );
      }
    } else if (event.type === "confirm_request") {
      const serverName =
        servers.find((item) => item.id === event.server)?.name ??
        t("tools.mcpVoiceConsole.unknownServer");
      confirm = {
        id: event.id,
        serverName,
        tool: event.tool,
        args: event.args,
      };
    } else if (event.type === "error") {
      if (isCriticalRunError(event.message)) {
        feed.push({ kind: "text", text: mcpConsoleError(event.message) });
      }
    } else if (event.type === "done") {
      runPhase = "idle";
      void persistActiveChatFeed();
      void refreshChats();
    }
    paint();
  };

  const runTask = async (): Promise<void> => {
    const prompt = taskText.trim();
    if (!prompt || isRunBusy()) {
      return;
    }
    if (!isMcpLlmRunnable(selectedLlm, llmOptions)) {
      feed.push({
        kind: "text",
        text: mcpConsoleError("tools.mcpVoiceConsole.llmNotForMcp"),
      });
      paint();
      return;
    }
    const chatId = await ensureActiveChat();
    feed.push({ kind: "user", text: prompt });
    runPhase = "starting";
    paint();
    const channel = new Channel<McpRunEvent>();
    channel.onmessage = appendEvent;
    try {
      await startMcpRun(chatId, prompt, selectedLlm, channel);
      taskText = "";
      if (runPhase === "starting") {
        runPhase = "running";
      }
      paint();
    } catch (error) {
      const message = String(error);
      if (isCriticalRunError(message)) {
        feed.push({ kind: "text", text: mcpConsoleError(message) });
      }
      try {
        const active = await isMcpRunActive();
        runPhase = active ? (runPhase === ("stopping" as RunPhase) ? "stopping" : "running") : "idle";
      } catch {
        runPhase = "idle";
      }
      paint();
    }
  };

  const applySettingsResponse = (
    response: import("../api").McpConsoleSettingsResponse,
  ): void => {
    settingsUsingModelDefaults = response.usingModelDefaults;
    recommendedProfile = response.recommended;
    settings = {
      systemPrompt: response.systemPrompt,
      maxSteps: response.maxSteps,
      openaiModel: response.openaiModel,
      autoSubmitEnabled: response.autoSubmitEnabled,
      autoSubmitPauseMs: response.autoSubmitPauseMs,
      focusHotkey: response.focusHotkey,
      toolCallTimeoutSec: response.toolCallTimeoutSec,
      connectTimeoutSec: response.connectTimeoutSec,
      toolConsentGranted: response.toolConsentGranted,
    };
  };

  const refreshAgentSettings = async (): Promise<void> => {
    const response = await getMcpConsoleSettings(selectedLlm);
    applySettingsResponse(response);
    if (settingsOpen) {
      paint();
    }
  };

  const saveSettingsFromModal = async (): Promise<void> => {
    if (!settings) {
      return;
    }
    settings = {
      ...settings,
      maxSteps: clampAgentSteps(
        Number(root.querySelector<HTMLInputElement>("[data-settings-steps]")?.value ?? 20),
      ),
      openaiModel:
        root.querySelector<HTMLSelectElement>("[data-settings-openai-model]")?.value ??
        settings.openaiModel,
      systemPrompt:
        root.querySelector<HTMLTextAreaElement>("[data-settings-prompt]")?.value ??
        settings.systemPrompt,
    };
    await saveMcpConsoleSettings(selectedLlm, settings);
    settingsUsingModelDefaults = false;
    settingsOpen = false;
    paint();
  };

  void (async () => {
    try {
      await reconnectMcpServers();
      [servers, chats, llmOptions] = await Promise.all([
        listMcpServers(),
        listMcpChats(),
        listMcpAgentLlmOptions(),
      ]);
      if (llmOptions.length > 0) {
        const defaultId = firstMcpCapableLlmId(llmOptions) ?? llmOptions[0]?.id ?? "openai";
        selectedLlm = isMcpLlmRunnable(selectedLlm, llmOptions)
          ? selectedLlm
          : defaultId;
      }
      if (chats.length === 0) {
        await ensureActiveChat();
        chats = await listMcpChats();
      } else {
        await loadChat(chats[0]?.id ?? "");
      }
      await refreshAgentSettings();
      try {
        runPhase = (await isMcpRunActive()) ? "running" : "idle";
      } catch {
        runPhase = "idle";
      }
      paint();
      unlistens.push(
        await listen(EVENTS.mcpServerStatusChanged, () => {
          void refreshServers();
        }),
      );
    } catch (error) {
      feed = [{ kind: "text", text: mcpConsoleError(String(error)) }];
      paint();
    }
  })();

  document.addEventListener("keydown", (event) => {
    if ((event.ctrlKey || event.metaKey) && event.key === "Enter") {
      event.preventDefault();
      void runTask();
    }
    if (event.key === "Escape") {
      if (isRunBusy()) {
        requestStopRun();
      } else {
        taskText = "";
        paint();
      }
    }
  });

  return {
    dispose: () => {
      for (const unlisten of unlistens) {
        void unlisten();
      }
    },
  };
}
