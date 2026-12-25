import { useTranslation } from "react-i18next";
import {
  Database,
  FolderOpen,
  FilePlus2,
} from "lucide-react";
import { ghostBtn } from "../ui/styles";
import { monoInput, sectionTitle } from "./formConstants";
import type { ConnectionForm } from "./useConnectionForm";

/** Archivo de SQLite (local o en el servidor) o de DuckDB. */
export function DatabaseFileSection({ filePath, setFilePath, engine, isFileEngine, transport, pickDatabaseFile }: Pick<ConnectionForm, "filePath" | "setFilePath" | "engine" | "isFileEngine" | "transport" | "pickDatabaseFile">) {
  const { t } = useTranslation("connection");

  return (
    <>
    {isFileEngine && (
      <section className="space-y-2">
        <div className={sectionTitle}>
          {engine === "duckdb" ? t("duckdb.title") : transport === "http" ? t("sqlite.titleHttp") : t("sqlite.titleLocal")}
        </div>
        <div className="flex items-center gap-2">
          <Database className="w-3.5 h-3.5 text-fg-muted shrink-0" />
          <input
            type="text"
            required
            data-sqlite-file
            value={filePath}
            onChange={(e) => setFilePath(e.target.value)}
            placeholder={
              engine === "duckdb"
                ? t("duckdb.placeholder")
                : transport === "http"
                  ? "/var/data/app.sqlite3"
                  : t("sqlite.placeholderLocal")
            }
            className={monoInput}
          />
          {transport !== "http" && (
            <>
              <button type="button" onClick={() => pickDatabaseFile(false)} className={`${ghostBtn} shrink-0 whitespace-nowrap`}>
                <FolderOpen className="w-3 h-3" />
                {t("sqlite.open")}
              </button>
              <button type="button" onClick={() => pickDatabaseFile(true)} className={`${ghostBtn} shrink-0 whitespace-nowrap`}>
                <FilePlus2 className="w-3 h-3" />
                {t("sqlite.new")}
              </button>
            </>
          )}
        </div>
        {engine === "duckdb" && <p className="text-[11px] leading-relaxed text-fg-muted">{t("duckdb.oneProgram")}</p>}
      </section>
    )}
    </>
  );
}
