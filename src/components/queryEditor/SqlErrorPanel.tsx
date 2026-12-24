import { useState } from "react";
import { useTranslation } from "react-i18next";
import { AlertCircle, ArrowLeftRight, Check, ChevronRight, Copy, Loader2, RotateCcw, Sparkles, Wand2 } from "lucide-react";
import type { SqlDiagnosticResult } from "../../types/database";
import type { SqlErrorInsight } from "../../services/sqlErrorInsight";
import { reportError } from "../../utils/errors";
import { ghostBtn, primaryBtn, secondaryBtn } from "../ui/styles";

interface SqlErrorPanelProps {
  diagnostic: SqlDiagnosticResult;
  /** What the message means, when the error is a known one. */
  insight: SqlErrorInsight | null;
  /** Writes the suggested name in the editor; absent when it can't be placed. */
  onApplyFix?: () => void;
  /** Offer a retry over a direct connection (tunnel timeouts). */
  canRetryDirect: boolean;
  isRetryingDirect: boolean;
  onRetryDirect: () => void;
  /** Offer a retry without the client time limit (direct connection timeouts). */
  canRetryUnlimited?: boolean;
  onRetryUnlimited?: () => void;
  onFixWithAi: () => void;
}

/** SQL error in plain words: what failed, where, what to do; the original message stays at hand. */
export function SqlErrorPanel({
  diagnostic,
  insight,
  onApplyFix,
  canRetryDirect,
  isRetryingDirect,
  onRetryDirect,
  canRetryUnlimited = false,
  onRetryUnlimited,
  onFixWithAi,
}: SqlErrorPanelProps) {
  const { t } = useTranslation(["queryEditor", "errors"]);
  const [isCopiedError, setIsCopiedError] = useState(false);
  // An error we can't explain is best told by the server itself.
  const [isOriginalOpen, setIsOriginalOpen] = useState(!insight);

  const name = insight?.name;
  const headline = insight
    ? t(`errors:sqlInsight.${insight.kind}.${name ? "named" : "headline"}` as "errors:sqlInsight.syntax.named", {
        name: name ?? "",
      })
    : diagnostic.category;
  const hint = insight
    ? t(`errors:sqlInsight.${insight.kind}.hint` as "errors:sqlInsight.syntax.hint")
    : diagnostic.suggested_action;
  const location = insight?.location;

  const copyError = () => {
    navigator.clipboard.writeText(diagnostic.original_error).then(
      () => {
        setIsCopiedError(true);
        setTimeout(() => setIsCopiedError(false), 2000);
      },
      (err) => reportError(t("sqlError.copyErrorTitle"), err),
    );
  };

  return (
    <div role="alert" data-sql-error className="p-4 m-4 rounded-lg border border-line bg-surface text-xs overflow-y-auto min-h-0">
      <div className="flex items-start gap-2.5">
        <AlertCircle className="w-4 h-4 text-danger mt-0.5 shrink-0" />
        <div className="min-w-0 flex-1 space-y-3">
          <div className="space-y-1">
            <h2 className="text-sm font-semibold text-fg break-words select-text">{headline}</h2>
            <p className="text-fg-muted select-text">
              {insight?.fix ? t("sqlError.didYouMean", { name: insight.fix.replacement }) : hint}
            </p>
          </div>

          {location && (
            <pre
              data-sql-error-location
              className="px-3 py-2 rounded-md bg-canvas border border-line text-fg font-mono overflow-x-auto select-text"
            >
              <span className="text-fg-subtle select-none mr-3" title={t("sqlError.line", { line: location.line })}>
                {location.line}
              </span>
              {location.text.slice(0, location.start)}
              <mark className="bg-danger/20 text-fg underline decoration-danger decoration-wavy underline-offset-4">
                {location.text.slice(location.start, location.end)}
              </mark>
              {location.text.slice(location.end)}
            </pre>
          )}

          <div className="flex flex-wrap items-center gap-2">
            {insight?.fix && onApplyFix && (
              <button type="button" onClick={onApplyFix} className={primaryBtn}>
                <Wand2 className="w-3.5 h-3.5" />
                {t("sqlError.applyFix", { name: insight.fix.replacement })}
              </button>
            )}
            {canRetryDirect && (
              <button
                type="button"
                onClick={onRetryDirect}
                disabled={isRetryingDirect}
                title={t("sqlError.retryDirectTooltip")}
                className={primaryBtn}
              >
                {isRetryingDirect ? <Loader2 className="w-3.5 h-3.5 animate-spin" /> : <ArrowLeftRight className="w-3.5 h-3.5" />}
                {t("sqlError.retryDirect")}
              </button>
            )}
            {canRetryUnlimited && onRetryUnlimited && (
              <button type="button" onClick={onRetryUnlimited} title={t("sqlError.retryUnlimitedTooltip")} className={primaryBtn}>
                <RotateCcw className="w-3.5 h-3.5" />
                {t("sqlError.retryUnlimited")}
              </button>
            )}
            <button type="button" onClick={onFixWithAi} className={secondaryBtn}>
              <Sparkles className="w-3.5 h-3.5 text-accent" />
              {t("sqlError.fixWithAi")}
            </button>
            <button
              type="button"
              aria-expanded={isOriginalOpen}
              onClick={() => setIsOriginalOpen((open) => !open)}
              className={ghostBtn}
            >
              <ChevronRight className={`w-3.5 h-3.5 transition-transform ${isOriginalOpen ? "rotate-90" : ""}`} />
              {t("sqlError.original")}
            </button>
            <button type="button" onClick={copyError} title={t("sqlError.copyTooltip")} className={ghostBtn}>
              {isCopiedError ? <Check className="w-3.5 h-3.5 text-success" /> : <Copy className="w-3.5 h-3.5" />}
              {isCopiedError ? t("sqlError.copied") : t("sqlError.copyError")}
            </button>
          </div>

          {isOriginalOpen && (
            <div data-sql-error-original className="space-y-1.5 font-mono">
              <div className="whitespace-pre-wrap break-words text-fg-muted select-text">{diagnostic.original_error}</div>
              {(diagnostic.error_code || diagnostic.sqlstate) && (
                <div className="text-[11px] text-fg-subtle select-text">
                  {[
                    diagnostic.error_code && t("sqlError.code", { code: diagnostic.error_code }),
                    diagnostic.sqlstate && `SQLSTATE: ${diagnostic.sqlstate}`,
                  ]
                    .filter(Boolean)
                    .join(" · ")}
                </div>
              )}
            </div>
          )}
        </div>
      </div>
    </div>
  );
}
