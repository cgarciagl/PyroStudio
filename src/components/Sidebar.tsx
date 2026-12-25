import React, { useCallback, useRef, useState, type MouseEvent } from "react";
import { useTranslation } from "react-i18next";
import {
  Copy,
  Database,
  Edit3,
  FileCode2,
  FileSpreadsheet,
  Loader2,
  PanelLeftClose,
  Package,
  Play,
  Plus,
  RefreshCw,
  Search,
  SquareFunction,
  Table as TableIcon,
  ToggleLeft,
  ToggleRight,
  Trash2,
  Workflow,
  X,
  Zap,
} from "lucide-react";
import { reportError } from "../utils/errors";
import { sequenceNextValueSql } from "../utils/sequenceSql";
import { dbService } from "../services/tauriDb";
import { useConnectionStore } from "../stores/connectionStore";
import { useSchemaStore } from "../stores/schemaStore";
import { managesSchemas } from "../utils/databaseDdl";
import { useCapabilitiesStore } from "../stores/capabilitiesStore";
import {
  activeSavedConnectionId,
  connectionEngine,
  defaultServerDatabase,
  isViewTableType,
  type DatabaseSchema,
  type SavedConnection,
} from "../types/database";
import type { DbTool } from "./dbTools";
import { ConfirmModal } from "./ConfirmModal";
import { PostgresDatabaseSwitcher } from "./PostgresDatabaseSwitcher";
import { TableContextMenu } from "./TableContextMenu";
import { ConnectionSwitcher } from "./explorer/ConnectionSwitcher";
import { DatabaseList } from "./explorer/DatabaseList";
import { DatabasePicker } from "./explorer/DatabasePicker";
import { ExplorerMenu, type ExplorerMenuState, type MenuAction } from "./explorer/ExplorerMenu";
import { ObjectTree, type ObjectTreeActions, type TreeTarget } from "./explorer/ObjectTree";
import { ToolsPanel } from "./explorer/ToolsPanel";
import { ghostBtn, iconBtn, inputClass, tabClass } from "./ui/styles";

interface SidebarProps extends ObjectTreeActions {
  width?: number;
  onCollapse?: () => void;
  onRefresh?: () => void;
  isRefreshing?: boolean;
  databases: DatabaseSchema[];
  selectedDatabase: string | null;
  onSelectDatabase: (dbName: string) => void;
  /** Leaves the current connection and opens another saved one. */
  onSwitchConnection: (profile: SavedConnection) => void;
  onDisconnect: () => void;
  /** Switches the active PostgreSQL or SQL Server session to another database on the same server. */
  onSwitchPostgresDatabase?: (dbName: string) => void | Promise<void>;
  activeTable?: string;
  activeRoutine?: string;
  activeTrigger?: string;
  isDbListLoading: boolean;
  onOpenCreateDatabase?: () => void;
  /** Drops a database (a schema on PostgreSQL/Oracle); asks first. */
  onDropDatabase?: (dbName: string) => void;
  onOpenImportExcel?: (dbName: string, tableName?: string) => void;
  onDropTable?: (dbName: string, tableName: string) => void;
  onRenameTable?: (dbName: string, tableName: string) => void;
  onDuplicateTable?: (dbName: string, tableName: string) => void;
  onGenerateRagnos?: (dbName: string, tableName: string) => void;
  /** Asks for confirmation itself before emptying the table. */
  onTruncateTable?: (dbName: string, tableName: string) => void;
  /** Database-scoped tools listed in the Herramientas tab. */
  dbTools?: DbTool[];
}

type ExplorerTab = "objects" | "tools";

/** Explorer: connection and database on top, then the objects or the tools of that database. */
export const Sidebar: React.FC<SidebarProps> = ({
  width,
  onCollapse,
  onRefresh,
  isRefreshing = false,
  databases,
  selectedDatabase,
  onSelectDatabase,
  onSwitchConnection,
  onDisconnect,
  onSwitchPostgresDatabase,
  activeTable,
  activeRoutine,
  activeTrigger,
  isDbListLoading,
  onOpenCreateDatabase,
  onDropDatabase,
  onOpenImportExcel,
  onDropTable,
  onRenameTable,
  onDuplicateTable,
  onGenerateRagnos,
  onTruncateTable,
  dbTools = [],
  ...treeActions
}) => {
  const { t } = useTranslation("shell");
  const { onSelectTable, onSelectRoutine, onSelectTrigger, onNewQueryTab } = treeActions;
  const { onOpenCreateTable, onOpenCreateRoutine, onOpenCreateTrigger, onOpenSqlExport } = treeActions;
  const { dropSequence, dropEvent, toggleEvent } = useSchemaStore();
  const isLoadingObjects = useSchemaStore((s) => !!selectedDatabase && !!s.isLoadingTables[selectedDatabase]);
  const hasObjects = useSchemaStore((s) => !!selectedDatabase && !!s.tables[selectedDatabase]);
  const { engine } = useCapabilitiesStore();
  const connectionConfig = useConnectionStore((s) => s.connectionStatus.config);
  const isSwitchingDatabase = useConnectionStore((s) => s.isSwitchingDatabase);
  const connectionId = activeSavedConnectionId(connectionConfig);

  const [tab, setTab] = useState<ExplorerTab>("objects");
  const [searchTerm, setSearchTerm] = useState("");
  const [menu, setMenu] = useState<ExplorerMenuState | null>(null);
  const [tableMenu, setTableMenu] = useState<{ x: number; y: number; dbName: string; tableName: string; isView: boolean } | null>(null);
  const [tableToDrop, setTableToDrop] = useState<{ dbName: string; tableName: string } | null>(null);
  const [sequenceToDrop, setSequenceToDrop] = useState<{ dbName: string; sequenceName: string } | null>(null);
  const [eventToDrop, setEventToDrop] = useState<{ dbName: string; eventName: string } | null>(null);
  const treeRef = useRef<HTMLDivElement>(null);
  const closeMenu = useCallback(() => setMenu(null), []);
  const closeTableMenu = useCallback(() => setTableMenu(null), []);

  const usesSchemas = managesSchemas(engine);
  const switchesServerDatabase = (engine === "postgres" || engine === "sqlserver") && !!onSwitchPostgresDatabase;

  const copyName = (name: string): MenuAction => ({
    id: "copyName",
    label: t("sidebar.menu.copyName"),
    icon: Copy,
    run: () => void navigator.clipboard.writeText(name),
  });

  const createDatabaseAction: MenuAction | null = onOpenCreateDatabase
    ? {
        id: "newDatabase",
        label: t(usesSchemas ? "sidebar.menu.newSchema" : "sidebar.menu.newDatabase"),
        icon: Database,
        run: onOpenCreateDatabase,
      }
    : null;

  /** What can be created in a database, for the "New" button. */
  const creationItems = (db: string): (MenuAction | null)[] => {
    const items: (MenuAction | null)[] = [];
    if (onOpenCreateTable) items.push({ id: "newTable", label: t("sidebar.menu.newTable"), icon: TableIcon, run: () => onOpenCreateTable(db) });
    if (onOpenCreateRoutine) {
      items.push(
        { id: "newFunction", label: t("sidebar.menu.newFunction"), icon: SquareFunction, run: () => onOpenCreateRoutine(db, "FUNCTION") },
        { id: "newProcedure", label: t("sidebar.menu.newProcedure"), icon: Workflow, run: () => onOpenCreateRoutine(db, "PROCEDURE") },
      );
      if (engine === "oracle" || engine === "firebird") {
        items.push({ id: "newPackage", label: t("sidebar.menu.newPackage"), icon: Package, run: () => onOpenCreateRoutine(db, "PACKAGE") });
      }
    }
    if (onOpenCreateTrigger) items.push({ id: "newTrigger", label: t("sidebar.menu.newTrigger"), icon: Zap, run: () => onOpenCreateTrigger(db) });
    if (onOpenImportExcel) {
      items.push(null, { id: "importData", label: t("sidebar.menu.importData"), icon: FileSpreadsheet, run: () => onOpenImportExcel(db) });
    }
    return items;
  };

  const openNewMenu = (e: MouseEvent<HTMLButtonElement>) => {
    if (menu) {
      closeMenu();
      return;
    }
    const anchor = e.currentTarget;
    const box = anchor.getBoundingClientRect();
    const items = selectedDatabase ? creationItems(selectedDatabase) : [];
    if (createDatabaseAction) items.push(...(items.length > 0 ? [null] : []), createDatabaseAction);
    setMenu({ x: box.left, y: box.bottom + 4, items, anchor });
  };

  const openDatabaseMenu = (e: MouseEvent, db: string) => {
    e.preventDefault();
    e.stopPropagation();
    const items: (MenuAction | null)[] = [];
    if (db !== selectedDatabase) {
      items.push({ id: "activate", label: t("sidebar.menu.activateDb"), icon: Database, run: () => onSelectDatabase(db) });
    }
    if (onNewQueryTab) items.push({ id: "newQuery", label: t("sidebar.menu.newQuery"), icon: FileCode2, run: () => onNewQueryTab(undefined, db) });
    if (onOpenImportExcel) items.push({ id: "importData", label: t("sidebar.menu.importData"), icon: FileSpreadsheet, run: () => onOpenImportExcel(db) });
    if (onOpenSqlExport) items.push({ id: "exportSql", label: t("sidebar.menu.exportDatabaseSql"), icon: FileCode2, run: () => onOpenSqlExport(db) });
    items.push(copyName(db));
    if (onDropDatabase) {
      items.push(null, {
        id: "dropDatabase",
        label: t(usesSchemas ? "sidebar.menu.dropSchema" : "sidebar.menu.dropDatabase"),
        icon: Trash2,
        danger: true,
        run: () => onDropDatabase(db),
      });
    }
    setMenu({ x: e.clientX, y: e.clientY, title: db, badge: t(usesSchemas ? "sidebar.menu.schemaBadge" : "sidebar.menu.databaseBadge"), items });
  };

  const openObjectMenu = (e: MouseEvent, db: string, target: TreeTarget) => {
    e.preventDefault();
    e.stopPropagation();
    const at = { x: e.clientX, y: e.clientY };
    switch (target.type) {
      case "table":
        setTableMenu({ ...at, dbName: db, tableName: target.table.name, isView: isViewTableType(target.table.table_type) });
        return;
      case "routine":
        setMenu({
          ...at,
          title: target.name,
          badge: target.routineType.toLowerCase(),
          items: [
            { id: "open", label: t("sidebar.menu.openDdlEditor"), icon: Edit3, run: () => onSelectRoutine?.(db, target.name, target.routineType) },
            copyName(target.name),
          ],
        });
        return;
      case "trigger":
        setMenu({
          ...at,
          title: target.name,
          badge: t("sidebar.menu.triggerBadge"),
          items: [
            { id: "open", label: t("sidebar.menu.openDefinition"), icon: Zap, run: () => onSelectTrigger?.(db, target.name, target.table) },
            copyName(target.name),
          ],
        });
        return;
      case "sequence":
        setMenu({
          ...at,
          title: target.name,
          badge: t("sidebar.menu.sequenceBadge"),
          items: [
            {
              id: "nextValue",
              label: t("sidebar.menu.nextValue"),
              icon: Play,
              run: () => onNewQueryTab?.(sequenceNextValueSql(engine, db, target.name), db),
            },
            {
              id: "viewDdl",
              label: t("sidebar.menu.viewDdl"),
              icon: FileCode2,
              // The backend builds it for every engine; only MariaDB has SHOW CREATE SEQUENCE.
              run: () =>
                void dbService
                  .getSequenceDefinition(db, target.name)
                  .then((detail) => onNewQueryTab?.(detail.ddl, db))
                  .catch((err: unknown) => reportError(t("sidebar.menu.viewDdl"), err)),
            },
            copyName(target.name),
            null,
            {
              id: "drop",
              label: t("sidebar.menu.dropSequence"),
              icon: Trash2,
              danger: true,
              run: () => setSequenceToDrop({ dbName: db, sequenceName: target.name }),
            },
          ],
        });
        return;
      case "event":
        setMenu({
          ...at,
          title: target.name,
          badge: t("sidebar.menu.eventBadge"),
          items: [
            {
              id: "viewDdl",
              label: t("sidebar.menu.viewDdl"),
              icon: FileCode2,
              run: () => onNewQueryTab?.(`SHOW CREATE EVENT \`${db}\`.\`${target.name}\`;`, db),
            },
            {
              id: "toggle",
              label: t(target.enabled ? "sidebar.menu.disableEvent" : "sidebar.menu.enableEvent"),
              icon: target.enabled ? ToggleLeft : ToggleRight,
              run: () =>
                void toggleEvent(db, target.name, !target.enabled).catch((err: unknown) =>
                  reportError(t("sidebar.toggleEventError", { event: target.name }), err),
                ),
            },
            copyName(target.name),
            null,
            {
              id: "drop",
              label: t("sidebar.menu.dropEvent"),
              icon: Trash2,
              danger: true,
              run: () => setEventToDrop({ dbName: db, eventName: target.name }),
            },
          ],
        });
    }
  };

  const renderBody = () => {
    if (isDbListLoading && databases.length === 0) {
      return (
        <div className="flex flex-col items-center py-10 gap-2 text-xs text-fg-muted">
          <Loader2 className="w-5 h-5 animate-spin" />
          {t("sidebar.loadingDbs")}
        </div>
      );
    }
    if (!selectedDatabase) {
      return databases.length === 0 ? (
        <p className="py-8 px-3 text-center text-xs text-fg-muted">{t("sidebar.noDatabases")}</p>
      ) : (
        <>
          <p className="px-2.5 pb-1.5 text-[11px] text-fg-muted">
            {t(usesSchemas || engine === "sqlserver" ? "sidebar.chooseSchema" : "sidebar.chooseDatabase")}
          </p>
          <DatabaseList databases={databases} selected={null} engine={engine} onPick={onSelectDatabase} onMenu={openDatabaseMenu} />
        </>
      );
    }
    if (tab === "tools") return <ToolsPanel tools={dbTools} database={selectedDatabase} />;
    if (isLoadingObjects && !hasObjects) {
      return (
        <div className="flex items-center gap-2 py-2 px-2 text-xs text-fg-muted">
          <Loader2 className="w-3.5 h-3.5 animate-spin" />
          {t("sidebar.loadingSchema")}
        </div>
      );
    }
    return (
      <ObjectTree
        {...treeActions}
        database={selectedDatabase}
        connectionId={connectionId}
        searchTerm={searchTerm}
        activeTable={activeTable}
        activeRoutine={activeRoutine}
        activeTrigger={activeTrigger}
        onDropTable={onDropTable && ((tableName) => setTableToDrop({ dbName: selectedDatabase, tableName }))}
        onMenu={(e, target) => openObjectMenu(e, selectedDatabase, target)}
      />
    );
  };

  return (
    <aside
      style={{ width: width ? `${width}px` : undefined }}
      className="pyro-explorer w-full flex flex-col h-full select-none shrink-0 text-fg"
    >
      <div data-explorer-header className="shrink-0 p-2 space-y-1.5 border-b border-line">
        <div className="flex items-start gap-0.5">
          <ConnectionSwitcher onSwitch={onSwitchConnection} onDisconnect={onDisconnect} />
          {onCollapse && (
            <button type="button" onClick={onCollapse} title={t("sidebar.hideTitle")} aria-label={t("sidebar.hideTitle")} className={`${iconBtn} mt-1`}>
              <PanelLeftClose className="w-3.5 h-3.5" />
            </button>
          )}
        </div>
        {switchesServerDatabase && onSwitchPostgresDatabase && (
          <PostgresDatabaseSwitcher
            currentDatabase={connectionConfig?.database?.trim() || defaultServerDatabase(connectionEngine(connectionConfig))}
            connectionKey={`${connectionId ?? ""}|${connectionConfig?.host ?? ""}|${connectionConfig?.port ?? ""}|${connectionConfig?.user ?? ""}`}
            isSwitching={isSwitchingDatabase}
            onSwitchDatabase={onSwitchPostgresDatabase}
          />
        )}
        {selectedDatabase && (
          <DatabasePicker
            databases={databases}
            selected={selectedDatabase}
            engine={engine}
            filePath={connectionConfig?.file_path}
            onSelect={onSelectDatabase}
            onMenu={openDatabaseMenu}
          />
        )}
      </div>

      <div className="shrink-0 px-2 flex items-center justify-between gap-2 border-b border-line">
        <div role="tablist" aria-label={t("sidebar.title")} className="flex">
          {(["objects", "tools"] as const).map((id) => (
            <button
              key={id}
              type="button"
              role="tab"
              data-explorer-tab={id}
              aria-selected={tab === id}
              onClick={() => setTab(id)}
              className={tabClass(tab === id)}
            >
              {t(id === "objects" ? "sidebar.objects" : "sidebar.tools")}
            </button>
          ))}
        </div>
        {(selectedDatabase || createDatabaseAction) && (
          <button type="button" data-new-object onClick={openNewMenu} aria-haspopup="menu" aria-expanded={!!menu?.anchor} className={`${ghostBtn} px-1.5`}>
            <Plus className="w-3.5 h-3.5" />
            {t("sidebar.new")}
          </button>
        )}
      </div>

      {tab === "objects" && selectedDatabase && (
        <div className="shrink-0 p-2 flex items-center gap-1">
          <div data-explorer-search className="relative flex-1 min-w-0">
            <Search className="w-3.5 h-3.5 absolute left-2.5 top-1/2 -translate-y-1/2 text-fg-subtle pointer-events-none" />
            <input
              type="text"
              placeholder={t("sidebar.filterPlaceholder")}
              aria-label={t("sidebar.filterPlaceholder")}
              value={searchTerm}
              onChange={(e) => setSearchTerm(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Escape" && searchTerm) {
                  e.stopPropagation();
                  setSearchTerm("");
                } else if (e.key === "ArrowDown") {
                  e.preventDefault();
                  treeRef.current?.querySelector<HTMLElement>("[data-tree-row]")?.focus();
                }
              }}
              className={`${inputClass} pl-8 pr-7`}
            />
            {searchTerm && (
              <button
                type="button"
                onClick={() => setSearchTerm("")}
                aria-label={t("welcome.clearSearchAria")}
                className="absolute right-2 top-1/2 -translate-y-1/2 p-0.5 rounded text-fg-subtle hover:text-fg"
              >
                <X className="w-3.5 h-3.5" />
              </button>
            )}
          </div>
          {onRefresh && (
            <button
              type="button"
              data-explorer-refresh
              onClick={onRefresh}
              disabled={isRefreshing}
              title={t("header.refreshTitle")}
              aria-label={t("header.refreshTitle")}
              className={iconBtn}
            >
              <RefreshCw className={`w-3.5 h-3.5 ${isRefreshing ? "animate-spin" : ""}`} />
            </button>
          )}
        </div>
      )}

      <div ref={treeRef} className={`flex-1 min-h-0 overflow-y-auto px-2 pb-2 ${tab === "objects" && selectedDatabase ? "" : "pt-2"}`}>
        {renderBody()}
      </div>

      {menu && <ExplorerMenu menu={menu} onClose={closeMenu} />}
      {tableMenu && (
        <TableContextMenu
          {...tableMenu}
          onClose={closeTableMenu}
          onOpen={(db, name) =>
            onSelectTable(
              db,
              (useSchemaStore.getState().tables[db] ?? []).find((table) => table.name === name) ?? { name, table_type: "BASE TABLE" },
            )
          }
          onNewQuery={onNewQueryTab}
          onCreateTrigger={onOpenCreateTrigger}
          onImport={onOpenImportExcel}
          onExport={onOpenSqlExport}
          onRename={onRenameTable}
          onDuplicate={onDuplicateTable}
          onGenerateRagnos={onGenerateRagnos}
          onTruncate={onTruncateTable}
          onDrop={onDropTable ? (dbName, tableName) => setTableToDrop({ dbName, tableName }) : undefined}
        />
      )}

      {/* Confirmation modal for dropping tables */}
      <ConfirmModal
        isOpen={!!tableToDrop}
        title={t("sidebar.confirmDropTableTitle")}
        message={t("sidebar.confirmDropTableMessage", { table: tableToDrop?.tableName, db: tableToDrop?.dbName })}
        details={t("sidebar.confirmDropTableDetails")}
        confirmText={t("sidebar.confirmDropTableButton")}
        variant="danger"
        onConfirm={() => {
          if (tableToDrop && onDropTable) {
            onDropTable(tableToDrop.dbName, tableToDrop.tableName);
          }
          setTableToDrop(null);
        }}
        onClose={() => setTableToDrop(null)}
      />

      {/* Confirmation modal for dropping sequences */}
      <ConfirmModal
        isOpen={!!sequenceToDrop}
        title={t("sidebar.confirmDropSeqTitle")}
        message={t("sidebar.confirmDropSeqMessage", { seq: sequenceToDrop?.sequenceName, db: sequenceToDrop?.dbName })}
        details={t("sidebar.confirmDropSeqDetails")}
        confirmText={t("sidebar.confirmDropSeqButton")}
        variant="danger"
        onConfirm={async () => {
          const target = sequenceToDrop;
          setSequenceToDrop(null);
          if (target) {
            try {
              await dropSequence(target.dbName, target.sequenceName);
            } catch (err) {
              reportError(t("sidebar.dropSeqError", { seq: target.sequenceName }), err);
            }
          }
        }}
        onClose={() => setSequenceToDrop(null)}
      />

      {/* Confirmation modal for dropping events */}
      <ConfirmModal
        isOpen={!!eventToDrop}
        title={t("sidebar.confirmDropEventTitle")}
        message={t("sidebar.confirmDropEventMessage", { event: eventToDrop?.eventName, db: eventToDrop?.dbName })}
        details={t("sidebar.confirmDropEventDetails")}
        confirmText={t("sidebar.confirmDropEventButton")}
        variant="danger"
        onConfirm={async () => {
          const target = eventToDrop;
          setEventToDrop(null);
          if (target) {
            try {
              await dropEvent(target.dbName, target.eventName);
            } catch (err) {
              reportError(t("sidebar.dropEventError", { event: target.eventName }), err);
            }
          }
        }}
        onClose={() => setEventToDrop(null)}
      />
    </aside>
  );
};

