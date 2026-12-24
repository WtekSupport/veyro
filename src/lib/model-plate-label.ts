import type { LlmModelKind, LocalSttFamily, LocalSttFamilyInfo, LlmModelInfo } from "../api";
import { t } from "../i18n";
import type { MessageKey } from "../i18n/locales/en";

export function localSttFamilyPlateLabel(
  families: LocalSttFamilyInfo[],
  family: LocalSttFamily,
): string {
  const entry = families.find((item) => item.family === family);
  const key = (entry?.plate_i18n_key ?? entry?.name_i18n_key) as MessageKey | undefined;
  return key ? t(key) : family;
}

export function llmModelPlateLabel(models: LlmModelInfo[], kind: LlmModelKind): string {
  const entry = models.find((item) => item.kind === kind);
  const key = (entry?.plate_i18n_key ?? entry?.settings_name_i18n_key) as
    | MessageKey
    | undefined;
  return key ? t(key) : kind;
}
