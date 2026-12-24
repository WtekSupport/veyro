import { emit } from "@tauri-apps/api/event";
import { createMcpVoiceConsoleController } from "./components/tool-mcp-voice-console-ui";
import { EVENTS } from "./api";
import { getSettings } from "./api";
import { setLocale, t } from "./i18n";

async function bootstrap(): Promise<void> {
  const root = document.querySelector<HTMLDivElement>("#tool-mcp-voice-console-app");
  if (!root) {
    return;
  }

  try {
    const settings = await getSettings();
    setLocale(settings.ui_locale);
  } catch {
    setLocale("en");
  }

  document.title = t("tools.mcpVoiceConsole.windowTitle");

  createMcpVoiceConsoleController(root);
  await emit(EVENTS.mcpVoiceConsoleWindowReady, {});
}

window.addEventListener("DOMContentLoaded", () => {
  void bootstrap();
});
