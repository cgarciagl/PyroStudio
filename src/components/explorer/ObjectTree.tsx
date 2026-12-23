import { useState, type MouseEvent, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { FileCode2, Hash, Trash2, Zap } from "lucide-react";
import { ObjectIcon, type DbObjectKind } from "../objectIcons";
import { openObjectBrowser, type BrowsableKind } from "../objectBrowser";
import { QueriesNode, useDatabaseQueries } from "../SavedQueriesFolder";
import { useSchemaStore } from "../../stores/schemaStore";
import { useCapabilitiesStore } from "../../stores/capabilitiesStore";
import { useObjectGroups } from "../../services/objectGroupsStorage";
import { getFolders, type GroupKind } from "../../utils/objectGroups";
import { sequenceStateSql } from "../../utils/sequenceSql";
import { uiLocale } from "../../i18n/format";
import {
  isViewTableType,
  type EventMetadata,
  type RoutineMetadata,
  type SequenceMetadata,
  type TableMetadata,
  type TriggerMetadata,
} from "../../types/database";
import { TreeGroup, TreeItem, handleTreeKeyDown } from "./TreeRow";

export type RoutineType = "PROCEDURE" | "FUNCTION" | "PACKAGE";

/** Object the user right-clicked. */
export type TreeTarget =
  | { type: "table"; table: TableMetadata }
  | { type: "routine"; name: string; routineType: RoutineType }
  | { type: "trigger"; name: string; table?: string }
  | { type: "sequence"; name: string }
  | { type: "event"; name: string; enabled: boolean };

export interface ObjectTreeActions {
  onSelectTable: (dbName: string, table: TableMetadata) => void;
  onSelectRoutine?: (dbName: string, routineName: string, routineType: RoutineType) => void;
  onSelectTrigger?: (dbName: string, triggerName: string, triggerTable?: string) => void;
  onNewQueryTab?: (sql?: string, dbName?: string) => void;
  onOpenCreateTable?: (dbName: string) => void;
  onOpenCreateRoutine?: (dbName: string, routineType: RoutineType) => void;
  onOpenCreateTrigger?: (dbName: string, tableName?: string) => void;
  onOpenSqlExport?: (dbName: string, tableName?: string) => void;
}

interface ObjectTreeProps extends ObjectTreeActions {
  database: string;
  connectionId?: string;
  /** Filter text; only groups with matches are shown while there is one. */
  searchTerm: string;
  activeTable?: string;
  activeRoutine?: string;
  activeTrigger?: string;
  onDropTable?: (table: string) => void;
  onMenu: (e: MouseEvent, target: TreeTarget) => void;
}

interface Group {
  id: string;
  kind: DbObjectKind;
  label: string;
  count: number;
  browse?: BrowsableKind;
  onCreate?: () => void;
  createTitle?: string;
  render: () => ReactNode;
}

const hoverBtn = "hidden group-hover:flex p-0.5 rounded text-fg-muted hover:bg-surface transition-colors";
const NONE: never[] = [];

/** Objects of the active database, grouped by kind. */
export function ObjectTree(props: ObjectTreeProps) {
  const { database: db, connectionId, searchTerm, activeTable, activeRoutine, activeTrigger, onMenu } = props;
  const { onSelectTable, onSelectRoutine, onSelectTrigger, onNewQueryTab, onDropTable } = props;
  const { onOpenCreateTable, onOpenCreateRoutine, onOpenCreateTrigger, onOpenSqlExport } = props;
  const { t } = useTranslation("shell");
  const tables = useSchemaStore((s) => s.tables[db]) ?? NONE;
  const routines = useSchemaStore((s) => s.routines[db]) ?? NONE;
  const triggers = useSchemaStore((s) => s.triggers[db]) ?? NONE;
  const sequences = useSchemaStore((s) => s.sequences[db]) ?? NONE;
  const events = useSchemaStore((s) => s.events[db]) ?? NONE;
  const { isSupported, supportsFeature, engine } = useCapabilitiesStore();
  const objectGroups = useObjectGroups(connectionId);
  const term = searchTerm.trim().toLowerCase();
  const { filtered: queries } = useDatabaseQueries(connectionId, db, term);
  // Keyed by database, so going back to one finds it as it was left.
  const [toggled, setToggled] = useState<Record<string, boolean>>({});

  const matching = <T extends { name: string }>(list: T[]): T[] =>
    term ? list.filter((item) => item.name.toLowerCase().includes(term)) : list;
  const isOpen = (key: string, byDefault = false) => !!term || (toggled[key] ?? byDefault);
  const toggle = (key: string, byDefault = false) =>
    setToggled((prev) => ({ ...prev, [key]: !(prev[key] ?? byDefault) }));

  const renderTable = (table: TableMetadata) => {
    const isView = isViewTableType(table.table_type);
    return (
      <TreeItem
        key={table.name}
        icon={<ObjectIcon kind={isView ? "views" : "tables"} className="w-3 h-3" />}
        label={table.name}
        isActive={activeTable === `${db}.${table.name}`}
        onOpen={() => onSelectTable(db, table)}
        onMenu={(e) => onMenu(e, { type: "table", table })}
        trailing={
          <>
            {table.rows_count != null && !isView && (
              <span className="text-fg-subtle font-mono flex items-center group-hover:hidden">
                <Hash className="w-2 h-2 opacity-60" />
                {table.rows_count.toLocaleString(uiLocale())}
              </span>
            )}
            {onOpenCreateTrigger && !isView && (
              <button
                type="button"
                tabIndex={-1}
                onClick={(e) => {
                  e.stopPropagation();
                  onOpenCreateTrigger(db, table.name);
                }}
                title={t("sidebar.createTriggerForTable", { table: table.name })}
                className={`${hoverBtn} hover:text-fg`}
              >
                <Zap className="w-3 h-3" />
              </button>
            )}
            {onOpenSqlExport && (
              <button
                type="button"
                tabIndex={-1}
                onClick={(e) => {
                  e.stopPropagation();
                  onOpenSqlExport(db, table.name);
                }}
                title={t("sidebar.exportTableSql", { table: table.name })}
                className={`${hoverBtn} hover:text-fg`}
              >
                <FileCode2 className="w-3 h-3" />
              </button>
            )}
            {onDropTable && !isView && (
              <button
                type="button"
                tabIndex={-1}
                onClick={(e) => {
                  e.stopPropagation();
                  onDropTable(table.name);
                }}
                title={t("sidebar.dropTableTitle", { table: table.name })}
                className={`${hoverBtn} hover:text-danger`}
              >
                <Trash2 className="w-3 h-3" />
              </button>
            )}
          </>
        }
      />
    );
  };

  const renderRoutine = (routineType: RoutineType) => (routine: RoutineMetadata) => (
    <TreeItem
      key={routine.name}
      icon={<ObjectIcon kind={routineType === "FUNCTION" ? "functions" : "procedures"} className="w-3 h-3" />}
      label={routine.name}
      isActive={activeRoutine === `${db}.${routine.name}`}
      onOpen={() => onSelectRoutine?.(db, routine.name, routineType)}
      onMenu={(e) => onMenu(e, { type: "routine", name: routine.name, routineType })}
    />
  );

  const renderTrigger = (trigger: TriggerMetadata) => {
    // PostgreSQL reuses trigger names across tables: show which one.
    const sharedName = triggers.filter((other) => other.name === trigger.name).length > 1;
    return (
      <TreeItem
        key={`${trigger.table_name}.${trigger.name}`}
        icon={<ObjectIcon kind="triggers" className="w-3 h-3" />}
        label={trigger.name}
        title={trigger.table_name}
        isActive={
          activeTrigger === `${db}.${trigger.table_name}.${trigger.name}` || activeTrigger === `${db}.${trigger.name}`
        }
        detail={sharedName && <span className="truncate text-fg-subtle">{trigger.table_name}</span>}
        trailing={
          <span className="text-fg-subtle font-mono">
            {trigger.timing[0]}
            {trigger.event[0]}
          </span>
        }
        onOpen={() => onSelectTrigger?.(db, trigger.name, trigger.table_name)}
        onMenu={(e) => onMenu(e, { type: "trigger", name: trigger.name, table: trigger.table_name })}
      />
    );
  };

  const renderSequence = (sequence: SequenceMetadata) => (
    <TreeItem
      key={sequence.name}
      icon={<ObjectIcon kind="sequences" className="w-3 h-3" />}
      label={sequence.name}
      onOpen={() => onNewQueryTab?.(sequenceStateSql(engine, db, sequence.name), db)}
      onMenu={(e) => onMenu(e, { type: "sequence", name: sequence.name })}
    />
  );

  const renderEvent = (event: EventMetadata) => {
    const enabled = event.status === "ENABLED";
    return (
      <TreeItem
        key={event.name}
        icon={<ObjectIcon kind="events" className="w-3 h-3" />}
        label={event.name}
        trailing={<span className="text-fg-subtle">{enabled ? t("sidebar.eventEnabled") : t("sidebar.eventPaused")}</span>}
        onOpen={() => onNewQueryTab?.(`SHOW CREATE EVENT \`${db}\`.\`${event.name}\`;`, db)}
        onMenu={(e) => onMenu(e, { type: "event", name: event.name, enabled })}
      />
    );
  };

  /** Rows of a kind, with the connection's object folders as foldable sub-nodes. */
  const inFolders = <T extends { name: string }>(kind: GroupKind, items: T[], renderItem: (item: T) => ReactNode) => {
    const folders = getFolders(objectGroups, db, kind);
    const names = Object.keys(folders).sort((a, b) => a.localeCompare(b, undefined, { sensitivity: "base" }));
    const grouped = new Set(names.flatMap((name) => folders[name]));
    return (
      <>
        {names.map((name) => {
          const members = items.filter((item) => folders[name].includes(item.name));
          if (term && members.length === 0) return null;
          const key = `${db}-${kind}-group-${name}`;
          return (
            <TreeGroup
              key={key}
              id={key}
              icon={<ObjectIcon kind="folder" open={isOpen(key)} />}
              label={name}
              count={members.length}
              isOpen={isOpen(key)}
              onToggle={() => toggle(key)}
            >
              {members.length > 0 ? members.map(renderItem) : <p className="px-1.5 text-[11px] text-fg-muted">{t("sidebar.emptyFolder")}</p>}
            </TreeGroup>
          );
        })}
        {items.filter((item) => !grouped.has(item.name)).map(renderItem)}
      </>
    );
  };

  const shownTables = matching(tables);
  const baseTables = shownTables.filter((table) => !isViewTableType(table.table_type));
  const views = shownTables.filter((table) => isViewTableType(table.table_type));
  const shownRoutines = matching(routines);
  const routineGroup = (routineType: RoutineType, kind: "functions" | "procedures", labels: { label: string; create: string }, browse?: BrowsableKind): Group => {
    const items = shownRoutines.filter((routine) => routine.routine_type === routineType);
    return {
      id: routineType === "PACKAGE" ? "packages" : kind,
      kind,
      label: labels.label,
      count: items.length,
      browse,
      onCreate: onOpenCreateRoutine && (() => onOpenCreateRoutine(db, routineType)),
      createTitle: labels.create,
      render: () => inFolders(kind, items, renderRoutine(routineType)),
    };
  };
  const shownTriggers = matching(triggers);
  const shownSequences = matching(sequences);
  const shownEvents = matching(events);

  const groups: Group[] = [
    {
      id: "tables",
      kind: "tables",
      label: t("sidebar.tables"),
      count: baseTables.length,
      browse: "tables",
      onCreate: onOpenCreateTable && (() => onOpenCreateTable(db)),
      createTitle: t("sidebar.newTable"),
      render: () =>
        baseTables.length > 0 ? inFolders("tables", baseTables, renderTable) : <p className="py-0.5 px-1.5 text-[11px] text-fg-muted">{t("sidebar.noTables")}</p>,
    },
    { id: "views", kind: "views", label: t("sidebar.views"), count: views.length, browse: "views", render: () => inFolders("views", views, renderTable) },
  ];
  if (supportsFeature("routines")) {
    groups.push(
      routineGroup("FUNCTION", "functions", { label: t("sidebar.functions"), create: t("sidebar.newFunction") }, "functions"),
      routineGroup("PROCEDURE", "procedures", { label: t("sidebar.procedures"), create: t("sidebar.newProcedure") }, "procedures"),
    );
    // No object browser lists packages: their header only folds the group.
    if (engine === "oracle" || engine === "firebird") {
      groups.push(routineGroup("PACKAGE", "procedures", { label: t("sidebar.packages"), create: t("sidebar.newPackage") }));
    }
  }
  groups.push({
    id: "queries",
    kind: "queries",
    label: t("savedQueries.title"),
    count: queries.length,
    browse: "queries",
    render: () => null,
  });
  groups.push({
    id: "triggers",
    kind: "triggers",
    label: t("sidebar.triggers"),
    count: shownTriggers.length,
    onCreate: onOpenCreateTrigger && (() => onOpenCreateTrigger(db)),
    createTitle: t("sidebar.newTrigger"),
    render: () => shownTriggers.map(renderTrigger),
  });
  if (supportsFeature("sequences") && isSupported("sequences")) {
    groups.push({ id: "sequences", kind: "sequences", label: t("sidebar.sequences"), count: shownSequences.length, render: () => shownSequences.map(renderSequence) });
  }
  if (supportsFeature("events") && isSupported("eventScheduler")) {
    groups.push({ id: "events", kind: "events", label: t("sidebar.events"), count: shownEvents.length, render: () => shownEvents.map(renderEvent) });
  }

  // Tables always stay, so an empty database still says so; the other empty groups share one line.
  const visible = groups.filter((group) => group.count > 0 || (!term && group.id === "tables"));
  const empty = term ? [] : groups.filter((group) => !visible.includes(group));

  if (visible.length === 0) {
    return <p className="py-6 px-3 text-center text-xs text-fg-muted">{t("sidebar.noMatchesIn", { query: searchTerm.trim(), db })}</p>;
  }

  return (
    <div role="tree" aria-label={db} data-object-tree onKeyDown={handleTreeKeyDown} className="space-y-0.5">
      {visible.map((group) => {
        if (group.id === "queries") {
          return (
            <QueriesNode key={group.id} connectionId={connectionId} database={db} searchTerm={term} onOpen={() => openObjectBrowser(db, "queries")} />
          );
        }
        const key = `${db}-${group.id}`;
        const byDefault = group.id === "tables";
        const { browse } = group;
        return (
          <TreeGroup
            key={group.id}
            id={group.id}
            icon={<ObjectIcon kind={group.kind} />}
            label={group.label}
            count={group.count}
            isOpen={isOpen(key, byDefault)}
            onToggle={() => toggle(key, byDefault)}
            onBrowse={browse && (() => openObjectBrowser(db, browse))}
            browseTitle={browse && t("sidebar.openKindTitle", { kind: group.label.toLowerCase(), db })}
            onCreate={group.onCreate}
            createTitle={group.createTitle}
          >
            {group.render()}
          </TreeGroup>
        );
      })}
      {empty.length > 0 && (
        <p data-empty-groups className="px-1.5 pt-1.5 text-[11px] leading-relaxed text-fg-subtle">
          {t("sidebar.emptyGroups")}{" "}
          {empty.map((group, i) => {
            const { browse } = group;
            return (
              <span key={group.id}>
                {i > 0 && ", "}
                {browse ? (
                  <button type="button" onClick={() => openObjectBrowser(db, browse)} className="hover:text-fg hover:underline">
                    {group.label.toLowerCase()}
                  </button>
                ) : (
                  group.label.toLowerCase()
                )}
              </span>
            );
          })}
        </p>
      )}
    </div>
  );
}
