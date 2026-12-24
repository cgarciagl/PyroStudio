import React, { useState, useEffect, useCallback } from "react";
import { defaultName, isDefaultName, templateWord } from "../utils/defaultObjectNames";
import { useTranslation } from "react-i18next";
import CodeMirror from "@uiw/react-codemirror";
import { sql } from "@codemirror/lang-sql";
import {
  Save,
  Play,
  Trash2,
  CheckCircle2,
  AlertCircle,
  Loader2,
  Code2,
  Layers,
  Database,
  Clock,
  Settings,
  FunctionSquare,
  } from "lucide-react";
import { dbService } from "../services/tauriDb";
import type { RoutineDetail, RoutineParam, QueryExecutionResult } from "../types/database";
import { useIsLightTheme } from "../stores/preferenceStore";
import { useEditorPreferences } from "./queryEditor/useEditorPreferences";
import { editorZoomExtension } from "./queryEditor/editorZoom";
import { ConfirmModal } from "./ConfirmModal";
import { primaryBtn } from "./ui/styles";
import { Modal } from "./ui/Modal";
import { errorText } from "../utils/errors";
import { useCapabilitiesStore } from "../stores/capabilitiesStore";
import { ENGINE_OPTIONS } from "./connection/formConstants";

interface RoutineEditorTabProps {
  database: string;
  routineName: string;
  routineType: "PROCEDURE" | "FUNCTION" | "PACKAGE";
  onRoutineDeleted?: (name: string) => void;
}

export const RoutineEditorTab: React.FC<RoutineEditorTabProps> = ({
  database,
  routineName,
  routineType,
  onRoutineDeleted,
}) => {
  const { t } = useTranslation("objects");
  const editorPrefs = useEditorPreferences();
  const engine = useCapabilitiesStore((state) => state.capabilities?.engine ?? state.engine);
  const isPostgres = engine === "postgres";
  const isOracle = engine === "oracle";
  const isFirebird = engine === "firebird";
  // Oracle and Firebird fold unquoted names to uppercase.
  const upperNames = isOracle || isFirebird;
  const engineLabel = engine === "oracle" ? "Oracle" : (ENGINE_OPTIONS.find((o) => o.id === engine)?.label ?? "SQL");
  const isLight = useIsLightTheme();
  const isNew =
    !routineName ||
    isDefaultName(routineName, "procedure") ||
    isDefaultName(routineName, "function") ||
    isDefaultName(routineName, "package");
  const defaultNewName =
    routineType === "PROCEDURE"
      ? upperNames ? defaultName("procedure").toUpperCase() : defaultName("procedure")
      : routineType === "PACKAGE"
        ? defaultName("package").toUpperCase()
        : upperNames ? defaultName("function").toUpperCase() : defaultName("function");
  const [name, setName] = useState(isNew ? defaultNewName : routineName);
  const [originalName, setOriginalName] = useState(isNew ? null : routineName);
  const currentType = routineType;
  const [code, setCode] = useState("");
  const [params, setParams] = useState<RoutineParam[]>([]);
  const [returnType, setReturnType] = useState<string | undefined>(undefined);

  const [isLoading, setIsLoading] = useState(false);
  const [isSaving, setIsSaving] = useState(false);
  const [feedback, setFeedback] = useState<{ success: boolean; message: string } | null>(null);

  // Test / Execution Modal State
  const [isTestModalOpen, setIsTestModalOpen] = useState(false);
  const [testParamValues, setTestParamValues] = useState<Record<string, string>>({});
  const [isExecuting, setIsExecuting] = useState(false);
  const [execResult, setExecResult] = useState<QueryExecutionResult | null>(null);
  const [execError, setExecError] = useState<string | null>(null);

  const loadRoutine = useCallback(async () => {
    if (isNew && isOracle) {
      const target = `"${database.replace(/"/g, '""')}"."${name.replace(/"/g, '""')}"`;
      if (currentType === "PROCEDURE") {
        setCode(
          `CREATE OR REPLACE PROCEDURE ${target} (\n  p_param1 IN NUMBER\n) AS\nBEGIN\n  DBMS_OUTPUT.PUT_LINE('PyroStudio: ' || p_param1);\nEND;`
        );
        setParams([{ mode: "IN", name: "P_PARAM1", data_type: "NUMBER" }]);
      } else if (currentType === "PACKAGE") {
        setCode(
          `CREATE OR REPLACE PACKAGE ${target} AS\n  FUNCTION ${templateWord("greetFunction")}(${templateWord("nameParam")} IN VARCHAR2) RETURN VARCHAR2;\nEND;\n/\n\nCREATE OR REPLACE PACKAGE BODY ${target} AS\n  FUNCTION ${templateWord("greetFunction")}(${templateWord("nameParam")} IN VARCHAR2) RETURN VARCHAR2 IS\n  BEGIN\n    RETURN '${templateWord("hello")}' || ${templateWord("nameParam")};\n  END;\nEND;\n/`
        );
        setParams([]);
      } else {
        setCode(
          `CREATE OR REPLACE FUNCTION ${target} (\n  p_param1 IN NUMBER\n) RETURN VARCHAR2 AS\nBEGIN\n  RETURN '${templateWord("valueLabel")}' || p_param1;\nEND;`
        );
        setParams([{ mode: "IN", name: "P_PARAM1", data_type: "NUMBER" }]);
        setReturnType("VARCHAR2");
      }
      return;
    }
    if (isNew && isFirebird) {
      // Firebird PSQL: one database per connection, so the name is not qualified.
      const target = `"${name.replace(/"/g, '""')}"`;
      if (currentType === "PROCEDURE") {
        setCode(
          `SET TERM ^ ;\n\nCREATE OR ALTER PROCEDURE ${target} (\n  P_PARAM1 INTEGER\n)\nRETURNS (\n  ${templateWord("resultColumn").toUpperCase()} VARCHAR(100)\n)\nAS\nBEGIN\n  ${templateWord("resultColumn").toUpperCase()} = 'PyroStudio: ' || P_PARAM1;\n  SUSPEND;\nEND^\n\nSET TERM ; ^`
        );
        setParams([
          { mode: "IN", name: "P_PARAM1", data_type: "INTEGER" },
          { mode: "OUT", name: templateWord("resultColumn").toUpperCase(), data_type: "VARCHAR(100)" },
        ]);
      } else if (currentType === "PACKAGE") {
        setCode(
          `SET TERM ^ ;\n\nCREATE OR ALTER PACKAGE ${target}\nAS\nBEGIN\n  FUNCTION ${templateWord("greetFunction").toUpperCase()}(${templateWord("nameParam").toUpperCase()} VARCHAR(50)) RETURNS VARCHAR(60);\nEND^\n\nRECREATE PACKAGE BODY ${target}\nAS\nBEGIN\n  FUNCTION ${templateWord("greetFunction").toUpperCase()}(${templateWord("nameParam").toUpperCase()} VARCHAR(50)) RETURNS VARCHAR(60)\n  AS\n  BEGIN\n    RETURN '${templateWord("hello")}' || ${templateWord("nameParam").toUpperCase()};\n  END\nEND^\n\nSET TERM ; ^`
        );
        setParams([]);
      } else {
        setCode(
          `SET TERM ^ ;\n\nCREATE OR ALTER FUNCTION ${target} (\n  P_PARAM1 INTEGER\n)\nRETURNS VARCHAR(100)\nAS\nBEGIN\n  RETURN '${templateWord("valueLabel")}' || P_PARAM1;\nEND^\n\nSET TERM ; ^`
        );
        setParams([{ mode: "IN", name: "P_PARAM1", data_type: "INTEGER" }]);
        setReturnType("VARCHAR(100)");
      }
      return;
    }
    if (isNew && isPostgres) {
      // PostgreSQL template: PL/pgSQL body between dollar quotes.
      const target = `"${database.replace(/"/g, '""')}"."${name.replace(/"/g, '""')}"`;
      if (currentType === "PROCEDURE") {
        setCode(
          `CREATE OR REPLACE PROCEDURE ${target}(\n p_param1 integer\n)\nLANGUAGE plpgsql\nAS $$\nBEGIN\n RAISE NOTICE 'PyroStudio: %', p_param1;\nEND;\n$$`
        );
        setParams([{ mode: "IN", name: "p_param1", data_type: "integer" }]);
      } else {
        setCode(
          `CREATE OR REPLACE FUNCTION ${target}(\n p_param1 integer\n)\nRETURNS varchar(100)\nLANGUAGE plpgsql\nAS $$\nBEGIN\n RETURN '${templateWord("valueLabel")}' || p_param1;\nEND;\n$$`
        );
        setParams([{ mode: "IN", name: "p_param1", data_type: "integer" }]);
        setReturnType("varchar(100)");
      }
      return;
    }
    if (isNew) {
      // Default template
      if (currentType === "PROCEDURE") {
        setCode(
          `CREATE PROCEDURE \`${database}\`.\`${name}\`(\n IN p_param1 INT,\n OUT ${templateWord("resultParam")} VARCHAR(100)\n)\nBEGIN\n -- ${templateWord("procedureComment")}\n SELECT '${templateWord("greeting")}' INTO ${templateWord("resultParam")};\nEND`
        );
        setParams([
          { mode: "IN", name: "p_param1", data_type: "INT" },
          { mode: "OUT", name: templateWord("resultParam"), data_type: "VARCHAR(100)" },
        ]);
      } else {
        setCode(
          `CREATE FUNCTION \`${database}\`.\`${name}\`(\n p_param1 INT\n)\nRETURNS VARCHAR(100) CHARSET utf8mb4\nDETERMINISTIC\nBEGIN\n DECLARE v_res VARCHAR(100);\n SET v_res = CONCAT('${templateWord("valueLabel")}', p_param1);\n RETURN v_res;\nEND`
        );
        setParams([{ mode: "IN", name: "p_param1", data_type: "INT" }]);
        setReturnType("VARCHAR(100)");
      }
      return;
    }

    setIsLoading(true);
    setFeedback(null);
    try {
      const detail: RoutineDetail = await dbService.getRoutineDefinition(
        database,
        routineName,
        currentType
      );
      setCode(detail.ddl || "");
      setParams(detail.params || []);
      setReturnType(detail.return_type);
      setName(detail.name);
      setOriginalName(detail.name);
    } catch (err: unknown) {
      const msg = errorText(err, t("routineEditor.loadError"));
      setFeedback({ success: false, message: msg });
    } finally {
      setIsLoading(false);
    }
  }, [database, routineName, currentType, isNew, isPostgres, isOracle, isFirebird, name, t]);

  useEffect(() => {
    loadRoutine();
  }, [loadRoutine]);

  const handleSave = async () => {
    if (!code.trim()) {
      setFeedback({ success: false, message: t("routineEditor.emptySqlError") });
      return;
    }

    setIsSaving(true);
    setFeedback(null);
    try {
      await dbService.saveRoutine(database, originalName, currentType, code);
      setOriginalName(name);
      setFeedback({
        success: true,
        message: t("routineEditor.saveSuccess", {
          type:
            currentType === "PROCEDURE"
              ? t("routineEditor.procedureLabel")
              : currentType === "PACKAGE"
                ? t("routineEditor.packageLabel")
                : t("routineEditor.functionLabel"),
          database,
        }),
      });
      setTimeout(() => setFeedback(null), 4000);
    } catch (err: unknown) {
      const msg = errorText(err, t("routineEditor.saveError"));
      setFeedback({ success: false, message: msg });
    } finally {
      setIsSaving(false);
    }
  };

  const [showDeleteConfirm, setShowDeleteConfirm] = useState(false);

  const handleDelete = () => {
    setShowDeleteConfirm(true);
  };

  const executeDelete = async () => {
    setShowDeleteConfirm(false);
    try {
      await dbService.dropRoutine(database, name, currentType);
      if (onRoutineDeleted) {
        onRoutineDeleted(name);
      }
    } catch (err: unknown) {
      const msg = errorText(err, t("routineEditor.dropError"));
      setFeedback({ success: false, message: msg });
    }
  };

  const handleOpenTestModal = () => {
    const initialVals: Record<string, string> = {};
    params
      .filter((p) => p.mode === "IN" || p.mode === "INOUT")
      .forEach((p) => {
        initialVals[p.name] = "";
      });
    setTestParamValues(initialVals);
    setExecResult(null);
    setExecError(null);
    setIsTestModalOpen(true);
  };

  const handleExecuteTest = async (e: React.FormEvent) => {
    e.preventDefault();
    setIsExecuting(true);
    setExecResult(null);
    setExecError(null);

    const inParams = params.filter((p) => p.mode === "IN" || p.mode === "INOUT");
    const argsArray = inParams.map((p) => {
      const rawVal = testParamValues[p.name];
      if (rawVal === undefined || rawVal === "") return null;
      const upperType = p.data_type.toUpperCase();
      if (
        upperType.includes("INT") ||
        upperType.includes("DECIMAL") ||
        upperType.includes("NUMERIC") ||
        upperType.includes("NUMBER") ||
        upperType.includes("FLOAT") ||
        upperType.includes("DOUBLE")
      ) {
        const n = Number(rawVal);
        return isNaN(n) ? rawVal : n;
      }
      return rawVal;
    });

    try {
      const result = await dbService.executeRoutine(
        database,
        name,
        currentType,
        argsArray
      );
      setExecResult(result);
    } catch (err: unknown) {
      const msg = errorText(err, t("routineEditor.execError"));
      setExecError(msg);
    } finally {
      setIsExecuting(false);
    }
  };

  const inParams = params.filter((p) => p.mode === "IN" || p.mode === "INOUT");

  return (
    <div className="pyro-view pyro-object-editor h-full flex flex-col bg-canvas text-fg overflow-hidden font-sans">
      {/* Top Action Toolbar */}
      <div data-object-editor-toolbar className="px-4 py-2.5 bg-raised border-b border-line flex items-center justify-between gap-3 shrink-0">
        <div className="flex items-center space-x-3">
          <div className="w-8 h-8 rounded-lg bg-accent-soft border border-accent/30 flex items-center justify-center text-accent-text">
            {currentType === "PROCEDURE" ? (
              <Settings className="w-4 h-4" />
            ) : (
              <FunctionSquare className="w-4 h-4" />
            )}
          </div>

          <div>
            <div className="flex items-center space-x-2">
              <span className="text-xs font-bold text-fg font-mono">
                {name}
              </span>
              <span className="text-[11px] font-bold px-1.5 py-0.5 rounded bg-accent-soft text-accent-text border border-accent/30 font-mono">
                {currentType}
              </span>
              {returnType && (
                <span className="text-[11px] text-fg-muted font-mono">
                  ➔ {returnType}
                </span>
              )}
            </div>
            <div className="flex items-center space-x-2 text-[11px] text-fg-muted">
              <span className="flex items-center space-x-1">
                <Database className="w-3 h-3 text-fg-subtle" />
                <span>{database}</span>
              </span>
              <span>•</span>
              <span>{t("routineEditor.paramsCount", { count: params.length })}</span>
            </div>
          </div>
        </div>

        {/* Buttons */}
        <div className="flex items-center space-x-2">
          {currentType !== "PACKAGE" && (
            <button
              type="button"
              onClick={handleOpenTestModal}
              className="flex items-center space-x-1.5 px-3 py-1.5 text-xs font-semibold hover:bg-hover border border-line text-success rounded transition-all shadow-xs"
            >
              <Play className="w-3.5 h-3.5 fill-emerald-400" />
              <span>{t("routineEditor.testRunBtn")}</span>
            </button>
          )}

          <button
            type="button"
            onClick={handleSave}
            disabled={isSaving}
            className={primaryBtn}
          >
            {isSaving ? (
              <Loader2 className="w-3.5 h-3.5 animate-spin" />
            ) : (
              <Save className="w-3.5 h-3.5" />
            )}
            <span>{t("routineEditor.saveBtn")}</span>
          </button>

          {!isNew && (
            <button
              type="button"
              onClick={handleDelete}
              title={t("routineEditor.dropTitle")}
              className="p-1.5 rounded hover:bg-hover border border-transparent text-fg-muted hover:text-danger transition-colors"
            >
              <Trash2 className="w-4 h-4" />
            </button>
          )}
        </div>
      </div>

      {/* Feedback Alert Bar */}
      {feedback && (
        <div
          className={`px-4 py-2 border-b text-xs flex items-center space-x-2 ${
            feedback.success
              ? "border-line text-success"
              : "border-line text-danger"
          }`}
        >
          {feedback.success ? (
            <CheckCircle2 className="w-4 h-4 text-success shrink-0" />
          ) : (
            <AlertCircle className="w-4 h-4 text-danger shrink-0" />
          )}
          <span className="font-mono">{feedback.message}</span>
        </div>
      )}

      {/* Main Content Area */}
      <div data-object-editor-body className="flex-1 flex overflow-hidden">
        {/* SQL Editor Area */}
        <div className="flex-1 flex flex-col border-r border-line overflow-hidden">
          <div className="px-3 py-1.5 bg-surface border-b border-line flex items-center justify-between text-[11px] text-fg-muted">
            <span className="flex items-center space-x-1.5">
              <Code2 className="w-3.5 h-3.5 text-fg-muted" />
              <span>{t("routineEditor.ddlHeader", { type: currentType })}</span>
            </span>
            <span className="font-mono text-fg-subtle">{t("routineEditor.syntaxLabel", { engine: engineLabel })}</span>
          </div>

          <div className="flex-1 overflow-auto bg-canvas">
            {isLoading ? (
              <div className="flex flex-col items-center justify-center h-full space-y-2 text-fg-subtle text-xs">
                <Loader2 className="w-5 h-5 animate-spin text-fg-muted" />
                <span>{t("routineEditor.loading")}</span>
              </div>
            ) : (
              <CodeMirror
                value={code}
                height="100%"
                extensions={[sql(), editorZoomExtension]}
                theme={isLight ? "light" : "dark"}
                onChange={(value) => setCode(value)}
                basicSetup={editorPrefs.basicSetup}
                style={editorPrefs.style}
                className="font-mono h-full"
              />
            )}
          </div>
        </div>

        {/* Parameters & Info Inspector Sidebar */}
        <div className="w-72 bg-canvas flex flex-col overflow-y-auto p-3 space-y-3 text-xs">
          <div>
            <span className="font-semibold text-fg flex items-center space-x-1.5">
              <Layers className="w-3.5 h-3.5 text-fg-muted" />
              <span>{t("routineEditor.paramsTitle", { count: params.length })}</span>
            </span>
            <p className="text-[11px] text-fg-subtle mt-0.5">
              {t("routineEditor.paramsSubtitle")}
            </p>
          </div>

          <div className="space-y-1.5">
            {params.length === 0 ? (
              <div className="text-[11px] text-fg-subtle italic p-2 bg-raised rounded border border-line">
                {t("routineEditor.noParams")}
              </div>
            ) : (
              params.map((p, idx) => (
                <div
                  key={idx}
                  className="p-2 bg-raised border border-line rounded text-[11px] space-y-0.5"
                >
                  <div className="flex items-center justify-between">
                    <span className="font-mono font-semibold text-accent-text">
                      {p.name}
                    </span>
                    <span
                      className={`text-[11px] font-bold px-1 rounded ${
                        p.mode === "IN"
                          ? "bg-raised text-fg-muted border border-line"
                          : p.mode === "OUT"
                          ? "text-warning border border-line"
                          : "bg-raised text-fg-muted border border-line"
                      }`}
                    >
                      {p.mode}
                    </span>
                  </div>
                  <div className="text-fg-muted font-mono text-[11px]">
                    {p.data_type}
                  </div>
                </div>
              ))
            )}
          </div>

          {returnType && (
            <div className="pt-2 border-t border-line">
              <span className="text-[11px] font-semibold text-fg">
                {t("routineEditor.returnType")}
              </span>
              <div className="mt-1 p-2 bg-raised border border-line rounded text-[11px] font-mono text-success">
                {returnType}
              </div>
            </div>
          )}

          <div className="pt-2 border-t border-line text-[11px] text-fg-muted space-y-1">
            <div className="font-semibold text-fg">{t("routineEditor.tipsTitle", { engine: engineLabel })}</div>
            <ul className="list-disc list-inside space-y-1 text-fg-muted text-[11px]">
              {currentType === "PACKAGE" ? (
                <li>{t("routineEditor.tipPackage")} <code className="text-accent-text font-mono">{name}.member(...)</code>.</li>
              ) : (
                <>
                  <li>{t("routineEditor.tipCall")} <code className="text-accent-text font-mono">{isOracle ? `BEGIN ${name}; END;` : isFirebird ? `EXECUTE PROCEDURE ${name}(...)` : `CALL ${name}()`}</code>.</li>
                  <li>{t("routineEditor.tipSelect")} <code className="text-accent-text font-mono">{isOracle ? `SELECT ${name} FROM dual` : isFirebird ? `SELECT ${name}(...) FROM RDB$DATABASE` : `SELECT ${name}()`}</code>.</li>
                </>
              )}
              <li>{t("routineEditor.tipTunnel")}</li>
            </ul>
          </div>
        </div>
      </div>

      {/* Interactive Execution / Test Modal */}
      {isTestModalOpen && (
        <Modal
          isOpen={true}
          onClose={() => setIsTestModalOpen(false)}
          title={<>{t("routineEditor.testModalTitle", { type: currentType === "PROCEDURE" ? t("routineEditor.procedureLabel") : t("routineEditor.functionLabel") })} <span className="font-mono">{name}</span></>}
          subtitle={<>{t("routineEditor.testModalSubtitle", { database })}</>}
          icon={<Play className="w-3.5 h-3.5" />}
          size="md"
          className="max-h-[85vh]"
          bodyClassName="flex flex-col overflow-hidden"
          closeOnBackdrop={false}
          closeOnEscape={false}
        >
          <form onSubmit={handleExecuteTest} className="flex-1 flex flex-col overflow-hidden">
              <div className="p-5 overflow-y-auto space-y-4 flex-1">
                {inParams.length === 0 ? (
                  <div className="text-xs text-fg-muted bg-surface p-3 rounded border border-line">
                    {t("routineEditor.noInputParams")}
                  </div>
                ) : (
                  <div className="space-y-3">
                    <label className="text-xs font-semibold text-fg">
                      {t("routineEditor.inputValuesTitle", { count: inParams.length })}
                    </label>
                    <div className="space-y-2">
                      {inParams.map((p) => (
                        <div
                          key={p.name}
                          className="grid grid-cols-3 gap-2 items-center bg-surface p-2.5 rounded-lg border border-line"
                        >
                          <div className="space-y-0.5">
                            <span className="text-xs font-mono font-bold text-accent-text">
                              {p.name}
                            </span>
                            <div className="text-[11px] text-fg-subtle font-mono">
                              {p.data_type} ({p.mode})
                            </div>
                          </div>
                          <div className="col-span-2">
                            <input
                              type="text"
                              value={testParamValues[p.name] ?? ""}
                              onChange={(e) =>
                                setTestParamValues((prev) => ({
                                  ...prev,
                                  [p.name]: e.target.value,
                                }))
                              }
                              placeholder={t("routineEditor.inputPlaceholder", { name: p.name })}
                              className="w-full px-3 py-1.5 text-xs bg-raised border border-line rounded text-fg font-mono placeholder:text-fg-subtle focus:outline-none focus:border-accent"
                            />
                          </div>
                        </div>
                      ))}
                    </div>
                  </div>
                )}

                {/* Error Result */}
                {execError && (
                  <div className="p-3 border border-line rounded-lg text-xs text-danger flex items-start space-x-2">
                    <AlertCircle className="w-4 h-4 text-danger mt-0.5 shrink-0" />
                    <span className="font-mono">{execError}</span>
                  </div>
                )}

                {/* Execution Success Result */}
                {execResult && (
                  <div className="space-y-2 pt-2 border-t border-line">
                    <div className="flex items-center justify-between text-xs text-success font-semibold">
                      <span className="flex items-center space-x-1">
                        <CheckCircle2 className="w-4 h-4" />
                        <span>{t("routineEditor.execSuccess")}</span>
                      </span>
                      <span className="text-fg-muted font-mono text-[11px] flex items-center space-x-1">
                        <Clock className="w-3 h-3" />
                        <span>{execResult.execution_time_ms} ms</span>
                      </span>
                    </div>

                    {execResult.rows && execResult.rows.length > 0 ? (
                      <div className="max-h-48 overflow-auto border border-line rounded-lg bg-surface">
                        <table className="w-full text-left text-xs font-mono border-collapse">
                          <thead>
                            <tr className="bg-raised border-b border-line text-fg">
                              {execResult.columns.map((col, i) => (
                                <th key={i} className="px-3 py-1.5 font-semibold">
                                  {col}
                                </th>
                              ))}
                            </tr>
                          </thead>
                          <tbody>
                            {execResult.rows.map((row, rIdx) => (
                              <tr
                                key={rIdx}
                                className="border-b border-line hover:bg-hover"
                              >
                                {row.map((val, cIdx) => (
                                  <td key={cIdx} className="px-3 py-1 text-fg">
                                    {val === null ? (
                                      <span className="text-fg-subtle italic">NULL</span>
                                    ) : typeof val === "object" ? (
                                      JSON.stringify(val)
                                    ) : (
                                      String(val)
                                    )}
                                  </td>
                                ))}
                              </tr>
                            ))}
                          </tbody>
                        </table>
                      </div>
                    ) : (
                      <div className="p-3 bg-surface rounded text-xs text-fg-muted font-mono">
                        {execResult.message || t("routineEditor.noResultSet")}
                      </div>
                    )}
                  </div>
                )}
              </div>

              {/* Modal Footer */}
              <div className="px-5 py-3 bg-raised border-t border-line flex items-center justify-end space-x-2">
                <button
                  type="button"
                  onClick={() => setIsTestModalOpen(false)}
                  className="px-3.5 py-1.5 text-xs text-fg-muted hover:text-fg rounded hover:bg-hover"
                >
                  {t("routineEditor.close")}
                </button>
                <button
                  type="submit"
                  disabled={isExecuting}
                  className="flex items-center space-x-1.5 px-4 py-1.5 text-xs font-semibold bg-accent-solid hover:bg-accent-solid-hover text-accent-fg rounded transition-all shadow-xs disabled:opacity-50"
                >
                  {isExecuting ? (
                    <Loader2 className="w-3.5 h-3.5 animate-spin" />
                  ) : (
                    <Play className="w-3.5 h-3.5 fill-white" />
                  )}
                  <span>{t("routineEditor.executeNow")}</span>
                </button>
              </div>
            </form>
        </Modal>
      )}

      <ConfirmModal
        isOpen={showDeleteConfirm}
        title={t("routineEditor.dropConfirmTitle", { type: currentType === "PROCEDURE" ? t("routineEditor.procedureLabel") : t("routineEditor.functionLabel") })}
        message={t("routineEditor.dropConfirmMsg", {
          target: currentType === "PROCEDURE" ? t("routineEditor.procedureLower") : t("routineEditor.functionLower"),
          name,
          database,
        })}
        details={t("routineEditor.dropConfirmDetails")}
        confirmText={t("routineEditor.dropConfirmBtn")}
        variant="danger"
        onConfirm={executeDelete}
        onClose={() => setShowDeleteConfirm(false)}
      />
    </div>
  );
};
