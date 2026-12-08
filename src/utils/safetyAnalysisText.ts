import type { TFunction } from "i18next";
import type { SqlSafetyAnalysis } from "../types/database";

export interface LocalizedSafetyText {
  operation: string;
  message: string;
  scope?: string;
}

/**
 * Texts of a Safe Mode analysis in the active language. The backend sends
 * i18n keys (`message_key`, `scope_key`, `operation_key`) plus their params;
 * the Spanish strings it also sends are only a fallback.
 */
export function localizeSafetyAnalysis(
  t: TFunction<"modals">,
  analysis: SqlSafetyAnalysis,
): LocalizedSafetyText {
  const params: Record<string, string> = { ...(analysis.i18n_params ?? {}) };
  if (params.reasonKey) {
    params.reason = t(`safeExecution.unclosed.${params.reasonKey}` as never, {
      defaultValue: params.reasonKey,
    }) as string;
  }
  const tr = (key: string | null | undefined, fallback: string): string =>
    key ? (t(key as never, { ...params, defaultValue: fallback }) as string) : fallback;

  return {
    operation: tr(
      analysis.operation_key && `safeExecution.operations.${analysis.operation_key}`,
      analysis.operation,
    ),
    message: tr(
      analysis.message_key && `safeExecution.messages.${analysis.message_key}`,
      analysis.message,
    ),
    scope: analysis.affected_scope
      ? tr(analysis.scope_key && `safeExecution.scopes.${analysis.scope_key}`, analysis.affected_scope)
      : undefined,
  };
}
