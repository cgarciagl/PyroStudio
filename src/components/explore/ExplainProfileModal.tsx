import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { Loader2 } from "lucide-react";
import type { DataProfile } from "../../types/dataProfile";
import { aiReadiness } from "../../services/aiReadiness";
import { aiService } from "../../services/aiService";
import { useAiStore } from "../../stores/aiStore";
import { useUIStore } from "../../stores/uiStore";
import { errorText } from "../../utils/errors";
import { profileSummary } from "../../utils/profileSummary";
import { MarkdownRenderer } from "../MarkdownRenderer";
import { Modal } from "../ui/Modal";
import { primaryBtn, secondaryBtn } from "../ui/styles";

interface ExplainProfileModalProps {
  profile: DataProfile;
  /** Table name, or title of the query. */
  name: string;
  onClose: () => void;
}

/** Shows what would be sent to the AI, and its reading of the profile. */
export function ExplainProfileModal({ profile, name, onClose }: ExplainProfileModalProps) {
  const { t } = useTranslation("explore");
  const config = useAiStore((s) => s.config);
  const readiness = aiReadiness(config);
  const summary = useMemo(() => profileSummary(profile, name), [profile, name]);
  const [answer, setAnswer] = useState<string | null>(null);
  const [isAsking, setIsAsking] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const ask = async () => {
    setIsAsking(true);
    setError(null);
    try {
      setAnswer(await aiService.explainProfileAi(summary, config));
    } catch (err) {
      setError(errorText(err));
    } finally {
      setIsAsking(false);
    }
  };

  return (
    <Modal
      isOpen
      onClose={onClose}
      title={t("ai.title")}
      subtitle={t("ai.subtitle", { name })}
      size="lg"
      footer={
        <>
          <span role="status" className="mr-auto text-[11px] text-fg-muted">
            {isAsking ? t("ai.asking") : answer ? t("ai.mayFail") : ""}
          </span>
          <button type="button" className={secondaryBtn} onClick={onClose}>{t("ai.close")}</button>
          {readiness.ready ? (
            <button type="button" className={primaryBtn} onClick={() => void ask()} disabled={isAsking}>
              {isAsking && <Loader2 className="w-3.5 h-3.5 animate-spin" />}
              {answer ? t("ai.again") : t("ai.ask")}
            </button>
          ) : (
            <button
              type="button"
              className={primaryBtn}
              onClick={() => {
                onClose();
                useUIStore.getState().openSettingsModal("ai");
              }}
            >
              {t("ai.settings")}
            </button>
          )}
        </>
      }
    >
      <div data-explain-profile className="space-y-4 text-xs">
        {!readiness.ready && (
          <p role="alert" className="text-fg">
            {readiness.title}. <span className="text-fg-muted">{readiness.message}</span>
          </p>
        )}
        {error && <p role="alert" className="text-danger">{error}</p>}
        {answer && <MarkdownRenderer content={answer} className="text-xs leading-relaxed" />}
        <details open={!answer}>
          <summary className="cursor-pointer font-medium text-fg">{t("ai.sentTitle")}</summary>
          <p className="mt-1.5 text-[11px] text-fg-muted">{t("ai.sentHint")}</p>
          <pre
            tabIndex={0}
            className="mt-2 max-h-[18rem] overflow-auto p-2.5 rounded-md bg-canvas border border-line text-[11px] leading-relaxed text-fg whitespace-pre-wrap break-words select-text"
          >
            {summary}
          </pre>
        </details>
      </div>
    </Modal>
  );
}
