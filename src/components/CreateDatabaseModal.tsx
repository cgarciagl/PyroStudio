import React, { useState } from "react";
import { useTranslation } from "react-i18next";
import {
  Database,
  Loader2,
  AlertCircle,
  Plus,
} from "lucide-react";
import { dbService } from "../services/tauriDb";
import { primaryBtn, secondaryBtn } from "./ui/styles";
import { Modal } from "./ui/Modal";
import { errorText } from "../utils/errors";
import { useCapabilitiesStore } from "../stores/capabilitiesStore";
import { createDatabaseSql, DATABASE_NAME_PATTERN } from "../utils/databaseDdl";

interface CreateDatabaseModalProps {
  isOpen: boolean;
  onClose: () => void;
  onDatabaseCreated: (dbName: string) => void;
}

const COMMON_CHARSETS_COLLATIONS: { charset: string; collation: string }[] = [
  { charset: "utf8mb4", collation: "utf8mb4_unicode_ci" },
  { charset: "utf8mb4", collation: "utf8mb4_general_ci" },
  { charset: "utf8mb4", collation: "utf8mb4_spanish_ci" },
  { charset: "utf8mb4", collation: "utf8mb4_spanish2_ci" },
  { charset: "utf8mb4", collation: "utf8mb4_bin" },
  { charset: "utf8mb4", collation: "utf8mb4_0900_ai_ci" },
  { charset: "utf8", collation: "utf8_general_ci" },
  { charset: "latin1", collation: "latin1_swedish_ci" },
];

export const CreateDatabaseModal: React.FC<CreateDatabaseModalProps> = ({
  isOpen,
  onClose,
  onDatabaseCreated,
}) => {
  const { t } = useTranslation("schema");
  const [dbName, setDbName] = useState("");
  const [oraclePassword, setOraclePassword] = useState("");
  const [selectedCollationIdx, setSelectedCollationIdx] = useState(0);
  const [isSubmitting, setIsSubmitting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  // PostgreSQL, DuckDB and Oracle schemas are PyroStudio's "database" level.
  const engine = useCapabilitiesStore((state) => state.capabilities?.engine ?? state.engine ?? "mysql");
  const isPlainSchema = engine === "postgres" || engine === "duckdb";
  const isOracle = engine === "oracle";
  const isSchemaEngine = isPlainSchema || isOracle;
  const k = <K extends "nameRequired" | "nameInvalid" | "createError" | "title" | "subtitle" | "nameLabel" | "namePlaceholder" | "submit">(
    key: K
  ) => (isSchemaEngine ? (`createDatabase.schema.${key}` as const) : (`createDatabase.${key}` as const));

  React.useEffect(() => {
    if (!isOpen) return;
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        onClose();
      }
    };
    window.addEventListener("keydown", handleKeyDown);
    return () => window.removeEventListener("keydown", handleKeyDown);
  }, [isOpen, onClose]);

  if (!isOpen) return null;

  const handleCreate = async (e: React.FormEvent) => {
    e.preventDefault();
    const cleanName = dbName.trim();

    if (!cleanName) {
      setError(t(k("nameRequired")));
      return;
    }

    // Letras, números, guiones bajos o medios.
    if (!DATABASE_NAME_PATTERN.test(cleanName)) {
      setError(t(k("nameInvalid")));
      return;
    }

    if (isOracle && !oraclePassword.trim()) {
      setError(t("createDatabase.schema.passwordRequired"));
      return;
    }

    setIsSubmitting(true);
    setError(null);

    const { charset, collation } = COMMON_CHARSETS_COLLATIONS[selectedCollationIdx];
    const targetName = isOracle && cleanName === cleanName.toLowerCase() ? cleanName.toUpperCase() : cleanName;
    const sql = createDatabaseSql(engine, targetName, charset, collation, oraclePassword);

    try {
      await dbService.executeConfirmedQuery(sql);
      onDatabaseCreated(targetName);
      setDbName("");
      setOraclePassword("");
      onClose();
    } catch (err: unknown) {
      const msg = errorText(err, t(k("createError")));
      setError(msg);
    } finally {
      setIsSubmitting(false);
    }
  };

  return (
    <Modal
      isOpen={true}
      onClose={onClose}
      title={<>{t(k("title"))}</>}
      subtitle={<>{t(k("subtitle"))}</>}
      icon={<Database className="w-5 h-5" />}
      size="sm"
      bodyClassName="flex flex-col overflow-hidden"
    >
      <form onSubmit={handleCreate} className="p-5 space-y-4">
          {error && (
            <div className="p-3 rounded-lg border border-line text-danger text-xs flex items-start space-x-2 animate-in fade-in">
              <AlertCircle className="w-4 h-4 text-danger shrink-0 mt-0.5" />
              <div className="font-mono">{error}</div>
            </div>
          )}

          <div className="space-y-1.5">
            <label className="block text-xs font-semibold text-fg">
              {t(k("nameLabel"))} <span className="text-accent-text">*</span>
            </label>
            <input
              type="text"
              autoFocus
              value={dbName}
              onChange={(e) => setDbName(e.target.value)}
              placeholder={t(k("namePlaceholder"))}
              className="w-full px-3 py-2 bg-canvas border border-line rounded-lg text-xs font-mono text-fg placeholder:text-fg-subtle focus:outline-hidden focus:border-accent transition-colors"
            />
          </div>

          {isOracle && (
          <div className="space-y-1.5">
            <label className="block text-xs font-semibold text-fg">
              {t("createDatabase.schema.passwordLabel")} <span className="text-accent-text">*</span>
            </label>
            <input
              type="password"
              autoComplete="new-password"
              value={oraclePassword}
              onChange={(e) => setOraclePassword(e.target.value)}
              placeholder={t("createDatabase.schema.passwordPlaceholder")}
              className="w-full px-3 py-2 bg-canvas border border-line rounded-lg text-xs font-mono text-fg placeholder:text-fg-subtle focus:outline-hidden focus:border-accent transition-colors"
            />
          </div>
          )}

          {!isSchemaEngine && (
          <div className="space-y-1.5">
            <label className="block text-xs font-semibold text-fg">
              {t("createDatabase.collationLabel")}
            </label>
            <select
              value={selectedCollationIdx}
              onChange={(e) => setSelectedCollationIdx(Number(e.target.value))}
              className="w-full px-3 py-2 bg-canvas border border-line rounded-lg text-xs font-mono text-fg focus:outline-hidden focus:border-accent transition-colors"
            >
              {COMMON_CHARSETS_COLLATIONS.map((item, idx) => (
                <option key={item.collation} value={idx}>
                  {t(`createDatabase.collations.${item.collation}`, { defaultValue: item.collation })}
                </option>
              ))}
            </select>
            <span className="text-[11px] text-fg-subtle block">
              {t("createDatabase.charsetPrefix")}{" "}
              <span className="text-fg-muted font-mono">
                {COMMON_CHARSETS_COLLATIONS[selectedCollationIdx].charset}
              </span>{" "}
              | {t("createDatabase.collatePrefix")}{" "}
              <span className="text-fg-muted font-mono">
                {COMMON_CHARSETS_COLLATIONS[selectedCollationIdx].collation}
              </span>
            </span>
          </div>
          )}

          <div className="pt-2 flex items-center justify-end space-x-2 select-none">
            <button
              type="button"
              onClick={onClose}
              disabled={isSubmitting}
              className={secondaryBtn}
            >
              {t("createDatabase.cancel")}
            </button>
            <button
              type="submit"
              disabled={isSubmitting || !dbName.trim() || (isOracle && !oraclePassword.trim())}
              className={primaryBtn}
            >
              {isSubmitting ? (
                <>
                  <Loader2 className="w-3.5 h-3.5 animate-spin" />
                  <span>{t("createDatabase.creating")}</span>
                </>
              ) : (
                <>
                  <Plus className="w-3.5 h-3.5" />
                  <span>{t(k("submit"))}</span>
                </>
              )}
            </button>
          </div>
        </form>
    </Modal>
  );
};

