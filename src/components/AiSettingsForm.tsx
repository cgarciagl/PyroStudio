import React, { useEffect, useImperativeHandle, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { AlertTriangle, CheckCircle2, ChevronRight, Loader2, Lock, RefreshCw, ShieldAlert, X, Zap } from "lucide-react";
import { useAiStore, DEFAULT_PROVIDER_CONFIGS } from "../stores/aiStore";
import { useUIStore } from "../stores/uiStore";
import { aiService } from "../services/aiService";
import { LOCAL_PROVIDERS } from "../services/aiReadiness";
import type { AiConfig, AiProviderType, ProviderSpecificConfig } from "../types/database";
import { SettingGroup, SettingRow, Switch } from "./settings/controls";
import type { PendingFormProps } from "./settings/pendingForm";
import { ghostBtn, iconBtn, inputClass, primaryBtn, secondaryBtn, selectClass } from "./ui/styles";
import { errorText } from "../utils/errors";

interface AiSettingsFormProps extends PendingFormProps {
  onSaved?: () => void;
}

type ProviderConfigs = Record<AiProviderType, ProviderSpecificConfig>;

const CLOUD_PROVIDERS: AiProviderType[] = ["gemini", "openrouter", "openai", "anthropic"];
const WITH_ENDPOINT: AiProviderType[] = ["ollama", "openai", "openrouter", "custom"];
const WITH_KEY: AiProviderType[] = [...CLOUD_PROVIDERS, "custom"];
const MIN_ANSWER_TOKENS = 256;
const MAX_ANSWER_TOKENS = 32768;

const MODEL_PRESETS: Partial<Record<AiProviderType, string[]>> = {
  gemini: ["gemini-3.5-flash-lite", "gemini-2.5-flash-lite", "gemini-3.8-flash", "gemini-3.7-flash", "gemini-3.8-pro"],
  openrouter: ["anthropic/claude-3.5-sonnet", "google/gemini-2.5-flash", "meta-llama/llama-3.3-70b-instruct", "deepseek/deepseek-chat", "openai/gpt-4o-mini", "qwen/qwen-2.5-coder-32b-instruct"],
  openai: ["gpt-4o-mini", "gpt-4o", "o3-mini", "gpt-3.5-turbo"],
  anthropic: ["claude-3-5-sonnet-20241022", "claude-3-5-haiku-20241022"],
  ollama: ["qwen2.5-coder", "deepseek-coder:6.7b", "llama3.2", "codellama", "mistral"],
  custom: ["qwen2.5-coder", "deepseek-coder", "llama3.3", "local-model"],
};

const ENDPOINT_PLACEHOLDERS: Partial<Record<AiProviderType, string>> = {
  openrouter: "https://openrouter.ai/api/v1/chat/completions",
  ollama: "http://localhost:11434",
  custom: "http://localhost:1234/v1/chat/completions",
  openai: "https://api.openai.com/v1/chat/completions",
};

const KEY_PLACEHOLDERS: Partial<Record<AiProviderType, string>> = {
  openrouter: "sk-or-v1-…",
  openai: "sk-…",
  gemini: "AIzaSy…",
  anthropic: "sk-ant-…",
};

const mergeProviders = (saved?: Partial<ProviderConfigs>): ProviderConfigs => {
  const merged = { ...DEFAULT_PROVIDER_CONFIGS };
  for (const key of Object.keys(saved ?? {}) as AiProviderType[]) {
    const value = saved?.[key];
    if (value) merged[key] = { ...merged[key], ...value };
  }
  return merged;
};

/** Values the form starts from (and goes back to on "Discard"). */
const draftFrom = (config: AiConfig) => {
  const providers = mergeProviders(config.providers as Partial<ProviderConfigs> | undefined);
  const own = providers[config.provider] ?? DEFAULT_PROVIDER_CONFIGS[config.provider];
  return {
    enabled: config.enabled,
    privacy: config.privacy_mode,
    provider: config.provider,
    model: config.model || own.model,
    endpoint: config.custom_endpoint ?? own.custom_endpoint ?? "",
    temperature: config.temperature ?? own.temperature ?? 0.2,
    maxTokens: config.max_tokens ?? own.max_tokens ?? 2048,
    /** Settings of the providers not selected right now. */
    providers,
  };
};
type Draft = ReturnType<typeof draftFrom>;

/** The draft with the visible fields stored under their provider, in a comparable shape. */
const settle = (d: Draft): Draft => {
  const model = d.model.trim() || DEFAULT_PROVIDER_CONFIGS[d.provider]?.model || "";
  const endpoint = d.endpoint.trim();
  const providers = { ...d.providers, [d.provider]: { model, custom_endpoint: endpoint, temperature: d.temperature, max_tokens: d.maxTokens } };
  return {
    ...d,
    model,
    endpoint,
    providers: Object.fromEntries(
      (Object.keys(DEFAULT_PROVIDER_CONFIGS) as AiProviderType[]).map((key) => {
        const p = providers[key];
        return [key, { model: p.model, custom_endpoint: p.custom_endpoint || "", temperature: p.temperature, max_tokens: p.max_tokens }];
      }),
    ) as ProviderConfigs,
  };
};

const credentialId = (provider: AiProviderType) => `ai_api_key_${provider}`;

/**
 * AI settings. Unlike the other sections they are stored with "Save": a provider
 * half typed (key, address, model) must not be used while the user is on it.
 */
export const AiSettingsForm: React.FC<AiSettingsFormProps> = ({ ref, onDirtyChange, onSaved }) => {
  const { t } = useTranslation("settings");
  const { config, saveConfig } = useAiStore();

  const [draft, setDraft] = useState<Draft>(() => draftFrom(config));
  const [apiKey, setApiKey] = useState("");
  const [hasStoredKey, setHasStoredKey] = useState(false);
  const [showAdvanced, setShowAdvanced] = useState(false);
  const [isTesting, setIsTesting] = useState(false);
  const [testResult, setTestResult] = useState<{ success: boolean; message: string; latencyMs?: number } | null>(null);
  const [localModels, setLocalModels] = useState<string[]>([]);
  const [isDetecting, setIsDetecting] = useState(false);
  const [detectStatus, setDetectStatus] = useState<{ success: boolean; message: string } | null>(null);

  const { provider, model } = draft;
  const isLocalServer = provider === "ollama" || provider === "custom";
  const patch = (changes: Partial<Draft>) => setDraft((d) => ({ ...d, ...changes }));

  const dirty = useMemo(
    () => apiKey.trim() !== "" || JSON.stringify(settle(draft)) !== JSON.stringify(settle(draftFrom(config))),
    [draft, apiKey, config],
  );
  useEffect(() => onDirtyChange?.(dirty), [dirty, onDirtyChange]);

  const discard = () => {
    setDraft(draftFrom(config));
    setApiKey("");
    setTestResult(null);
  };

  // The stored settings changed (saved here or elsewhere): start from them.
  useEffect(() => {
    setDraft(draftFrom(config));
    setApiKey("");
  }, [config]);

  /**
   * Lists the models of the local server. `pick` replaces a model that is not
   * installed; it stays off when just opening the form, which must not edit it.
   */
  const detectModels = async (endpoint: string, pick: boolean, isCurrent: () => boolean = () => true) => {
    setIsDetecting(true);
    setDetectStatus(null);
    try {
      const models = await aiService.listLocalAiModels(endpoint.trim() || undefined);
      if (!isCurrent()) return;
      setLocalModels(models);
      if (models.length > 0) {
        setDetectStatus({ success: true, message: t("aiSettings.detectFound", { count: models.length }) });
        if (pick) setDraft((d) => (models.includes(d.model) ? d : { ...d, model: models[0] }));
      } else {
        setDetectStatus({ success: false, message: t("aiSettings.detectEmpty") });
      }
    } catch (err: unknown) {
      if (isCurrent()) setDetectStatus({ success: false, message: errorText(err, t("aiSettings.detectError")) });
    } finally {
      if (isCurrent()) setIsDetecting(false);
    }
  };

  useEffect(() => {
    let current = true;
    aiService
      .hasAiApiKey(credentialId(provider))
      .then((has) => current && setHasStoredKey(has))
      .catch(() => current && setHasStoredKey(false));
    setLocalModels([]);
    setDetectStatus(null);
    setIsDetecting(false);
    if (isLocalServer) void detectModels(draft.endpoint, provider !== config.provider, () => current);
    return () => {
      current = false;
    };
    // Only when the provider changes; the address is checked with the button.
  }, [provider]);

  const changeProvider = (next: AiProviderType) => {
    setApiKey(""); // Never leak typed keys across providers
    setTestResult(null);
    setDraft((d) => {
      const { providers } = settle(d);
      const target = providers[next];
      return {
        ...d,
        providers,
        provider: next,
        model: target.model,
        endpoint: target.custom_endpoint || "",
        temperature: target.temperature ?? 0.2,
        maxTokens: target.max_tokens ?? 2048,
      };
    });
  };

  const save = async (): Promise<boolean> => {
    if (apiKey.trim()) {
      try {
        await aiService.saveAiApiKey(credentialId(provider), apiKey.trim());
        setHasStoredKey(true);
        setApiKey("");
      } catch (err: unknown) {
        useUIStore.getState().showAlert({
          title: t("aiSettings.vaultErrorTitle"),
          message: t("aiSettings.vaultErrorMessage"),
          details: errorText(err),
          variant: "danger",
          icon: "alert",
        });
        return false;
      }
    }
    const final = settle(draft);
    saveConfig({
      enabled: final.enabled,
      provider,
      model: final.model,
      credential_id: credentialId(provider),
      temperature: final.temperature,
      max_tokens: final.maxTokens,
      custom_endpoint: final.endpoint || undefined,
      privacy_mode: final.privacy,
      providers: final.providers,
    });
    onSaved?.();
    return true;
  };
  useImperativeHandle(ref, () => ({ save }));

  const testConnection = async () => {
    setIsTesting(true);
    setTestResult(null);
    if (apiKey.trim()) {
      try {
        await aiService.saveAiApiKey(credentialId(provider), apiKey.trim());
        setHasStoredKey(true);
      } catch {
        // continue
      }
    }
    const final = settle(draft);
    try {
      const res = await aiService.testAiProvider({
        enabled: true,
        provider,
        model: final.model,
        credential_id: credentialId(provider),
        temperature: final.temperature,
        max_tokens: 100,
        custom_endpoint: final.endpoint || undefined,
        privacy_mode: final.privacy,
      });
      setTestResult({
        success: true,
        message: t("aiSettings.testSuccess", { provider: res.provider, model: res.model }),
        latencyMs: res.latency_ms,
      });
    } catch (err: unknown) {
      setTestResult({ success: false, message: errorText(err, t("aiSettings.testError")) });
    } finally {
      setIsTesting(false);
    }
  };

  const groups: { label: string; options: [AiProviderType, string][] }[] = [
    {
      label: t("aiSettings.providerGroups.local"),
      options: [["ollama", "Ollama"], ["custom", t("aiSettings.providers.customName")]],
    },
    {
      label: t("aiSettings.providerGroups.cloud"),
      options: [["gemini", "Google Gemini"], ["openrouter", "OpenRouter"], ["openai", "OpenAI (ChatGPT)"], ["anthropic", "Anthropic Claude"]],
    },
    {
      label: t("aiSettings.providerGroups.other"),
      options: [["mock", t("aiSettings.providers.mockName")], ["none", t("aiSettings.providers.noneName")]],
    },
  ];
  const endpointHelp = {
    openrouter: t("aiSettings.endpointHelpOpenRouter"),
    ollama: t("aiSettings.endpointHelpOllama"),
    custom: t("aiSettings.endpointHelpCustom"),
    openai: t("aiSettings.endpointHelpOpenAi"),
  }[provider as string];
  const blockedByPrivacy = draft.privacy && provider !== "none" && !LOCAL_PROVIDERS.has(provider);
  const modelChoices = isLocalServer && localModels.length > 0 ? localModels : (MODEL_PRESETS[provider] ?? []);
  const monoInput = `${inputClass} font-mono`;

  return (
    <div className="flex flex-col h-full text-fg">
      <div className="flex-1 min-h-0 overflow-y-auto px-6 pb-6 space-y-5">
        <SettingGroup>
          <SettingRow title={t("aiSettings.enableAiTitle")} description={t("aiSettings.enableAiDescription")}>
            <Switch label={t("aiSettings.enableAiTitle")} checked={draft.enabled} onChange={(enabled) => patch({ enabled })} />
          </SettingRow>
          <SettingRow
            title={t("aiSettings.privacyTitle")}
            description={draft.privacy ? t("aiSettings.privacyOnDescription") : t("aiSettings.privacyOffDescription")}
          >
            <Switch label={t("aiSettings.privacyTitle")} checked={draft.privacy} onChange={(privacy) => patch({ privacy })} />
          </SettingRow>
        </SettingGroup>

        <SettingGroup title={t("aiSettings.providerLabel")}>
          <SettingRow
            title={t("aiSettings.providerLabel")}
            description={draft.privacy ? t("aiSettings.providerHintPrivate") : undefined}
            below={
              blockedByPrivacy && (
                <p role="status" className="flex items-start gap-2 text-[11px] text-warning">
                  <ShieldAlert className="w-3.5 h-3.5 shrink-0" /> {t("aiSettings.privacyBlocksProvider")}
                </p>
              )
            }
          >
            <select
              data-ai-provider
              aria-label={t("aiSettings.providerLabel")}
              value={provider}
              onChange={(e) => changeProvider(e.target.value as AiProviderType)}
              className={selectClass}
            >
              {groups.map((g) => (
                <optgroup key={g.label} label={g.label}>
                  {g.options.map(([id, name]) => (
                    <option key={id} value={id} disabled={draft.privacy && CLOUD_PROVIDERS.includes(id) && id !== provider}>
                      {name}
                    </option>
                  ))}
                </optgroup>
              ))}
            </select>
          </SettingRow>

          {WITH_KEY.includes(provider) && (
            <SettingRow
              title={t("aiSettings.apiKeyLabel")}
              description={
                hasStoredKey
                  ? t("aiSettings.apiKeySaved")
                  : provider === "custom"
                    ? t("aiSettings.apiKeyHelpCustom")
                    : t("aiSettings.apiKeyHelpDefault")
              }
              below={
                <input
                  type="password"
                  autoComplete="off"
                  aria-label={t("aiSettings.apiKeyLabel")}
                  value={apiKey}
                  onChange={(e) => setApiKey(e.target.value)}
                  placeholder={hasStoredKey ? "••••••••••••••••" : KEY_PLACEHOLDERS[provider]}
                  className={monoInput}
                />
              }
            >
              {hasStoredKey && <Lock className="w-3.5 h-3.5 text-success" aria-hidden />}
            </SettingRow>
          )}

          {WITH_ENDPOINT.includes(provider) && (
            <SettingRow
              title={t("aiSettings.apiUrlLabel")}
              description={endpointHelp}
              below={
                <input
                  type="text"
                  aria-label={t("aiSettings.apiUrlLabel")}
                  value={draft.endpoint}
                  onChange={(e) => patch({ endpoint: e.target.value })}
                  placeholder={ENDPOINT_PLACEHOLDERS[provider]}
                  className={monoInput}
                />
              }
            />
          )}

          {provider !== "none" && (
            <SettingRow
              title={t("aiSettings.modelLabel")}
              description={
                detectStatus && (
                  <span role="status" className={detectStatus.success ? "text-success" : "text-warning"}>
                    {detectStatus.message}
                  </span>
                )
              }
              below={
                <>
                  <input
                    type="text"
                    aria-label={t("aiSettings.modelLabel")}
                    value={model}
                    onChange={(e) => patch({ model: e.target.value })}
                    placeholder={t("aiSettings.modelPlaceholder")}
                    className={monoInput}
                  />
                  {modelChoices.length > 0 && (
                    <div className="flex flex-wrap gap-1.5">
                      {modelChoices.map((m) => (
                        <button
                          key={m}
                          type="button"
                          aria-pressed={model === m}
                          onClick={() => patch({ model: m })}
                          className={`text-[11px] font-mono px-2 py-0.5 rounded border transition-colors ${
                            model === m
                              ? "bg-elevated text-fg border-accent"
                              : "bg-surface text-fg-muted border-line hover:text-fg hover:border-line-strong"
                          }`}
                        >
                          {m}
                        </button>
                      ))}
                    </div>
                  )}
                </>
              }
            >
              {isLocalServer && (
                <button
                  type="button"
                  onClick={() => void detectModels(draft.endpoint, true)}
                  disabled={isDetecting}
                  title={t("aiSettings.detectButtonTitle")}
                  className={secondaryBtn}
                >
                  <RefreshCw className={`w-3.5 h-3.5 ${isDetecting ? "animate-spin" : ""}`} />
                  {isDetecting ? t("aiSettings.detecting") : t("aiSettings.detectModels")}
                </button>
              )}
            </SettingRow>
          )}
        </SettingGroup>

        {provider !== "none" && (
          <div>
            <button
              type="button"
              aria-expanded={showAdvanced}
              onClick={() => setShowAdvanced((v) => !v)}
              className={`${ghostBtn} -ml-2.5 mb-1.5`}
            >
              <ChevronRight className={`w-3.5 h-3.5 transition-transform ${showAdvanced ? "rotate-90" : ""}`} />
              {t("aiSettings.advanced")}
            </button>
            {showAdvanced && (
              <SettingGroup>
                <SettingRow title={t("aiSettings.temperatureLabel")} description={t("aiSettings.temperatureHint")}>
                  <div className="flex items-center gap-2.5">
                    <input
                      type="range"
                      min="0"
                      max="1"
                      step="0.05"
                      aria-label={t("aiSettings.temperatureLabel")}
                      value={draft.temperature}
                      onChange={(e) => patch({ temperature: parseFloat(e.target.value) })}
                      className="w-32 accent-[var(--pyro-accent)]"
                    />
                    <span className="w-8 text-right text-xs font-mono tabular-nums">{draft.temperature}</span>
                  </div>
                </SettingRow>
                <SettingRow title={t("aiSettings.maxTokensLabel")} description={t("aiSettings.maxTokensHint")}>
                  <AnswerLengthInput
                    label={t("aiSettings.maxTokensLabel")}
                    value={draft.maxTokens}
                    onChange={(maxTokens) => patch({ maxTokens })}
                  />
                </SettingRow>
              </SettingGroup>
            )}
          </div>
        )}
      </div>

      {/* Pinned test feedback above footer */}
      {testResult && (
        <div data-ai-feedback className="shrink-0 border-t border-line bg-canvas px-6 py-2.5 max-h-36 overflow-y-auto text-xs">
          <div
            role={testResult.success ? "status" : "alert"}
            className={`flex items-start gap-2.5 ${testResult.success ? "text-success" : "text-danger"}`}
          >
            {testResult.success ? <CheckCircle2 className="w-4 h-4 shrink-0" /> : <AlertTriangle className="w-4 h-4 shrink-0" />}
            <div className="flex-1 min-w-0 select-text">
              <div className="font-medium break-words">{testResult.message}</div>
              {testResult.latencyMs !== undefined && (
                <div className="text-[11px] mt-0.5 tabular-nums">{t("aiSettings.responseLatency", { ms: testResult.latencyMs })}</div>
              )}
            </div>
            <button type="button" onClick={() => setTestResult(null)} className={iconBtn} aria-label={t("aboutModal.close")}>
              <X className="w-3.5 h-3.5" />
            </button>
          </div>
        </div>
      )}

      {/* Footer */}
      <div
        className={`shrink-0 flex flex-wrap items-center gap-2 px-6 py-3 border-t bg-raised ${dirty ? "border-accent" : "border-line"}`}
      >
        <button type="button" onClick={() => void testConnection()} disabled={isTesting || provider === "none"} className={secondaryBtn}>
          {isTesting ? <Loader2 className="w-3.5 h-3.5 animate-spin" /> : <Zap className="w-3.5 h-3.5" />}
          {t("aiSettings.testConnection")}
        </button>
        <span className="flex-1 text-right text-xs text-fg-muted">{dirty && t("aiSettings.unsaved")}</span>
        {dirty && (
          <button type="button" onClick={discard} className={secondaryBtn}>
            {t("aiSettings.discard")}
          </button>
        )}
        <button type="button" onClick={() => void save()} disabled={!dirty} className={primaryBtn}>
          {t("aiSettings.saveConfig")}
        </button>
      </div>
    </div>
  );
};

/** Number typed freely and clamped on Enter or blur. */
function AnswerLengthInput({ value, onChange, label }: { value: number; onChange: (value: number) => void; label: string }) {
  const [text, setText] = useState(String(value));
  useEffect(() => setText(String(value)), [value]);
  const commit = () => {
    const n = Math.round(Number(text));
    const next = text.trim() && Number.isFinite(n) ? Math.min(MAX_ANSWER_TOKENS, Math.max(MIN_ANSWER_TOKENS, n)) : value;
    setText(String(next));
    if (next !== value) onChange(next);
  };
  return (
    <input
      type="number"
      aria-label={label}
      min={MIN_ANSWER_TOKENS}
      max={MAX_ANSWER_TOKENS}
      step={256}
      value={text}
      onChange={(e) => setText(e.target.value)}
      onBlur={commit}
      onKeyDown={(e) => e.key === "Enter" && commit()}
      className={`${inputClass} w-24 font-mono`}
    />
  );
}
