import type { DbEngine, ColumnDefinition } from "../../types/database";
import i18n from "../../i18n";

export const INTEGER_TYPES = [
  "INT",
  "INTEGER",
  "BIGINT",
  "SMALLINT",
  "TINYINT",
  "MEDIUMINT",
  "INT2",
  "INT4",
  "INT8",
];

/** Engines whose integer types take a display width (`BIGINT(20)`). */
const integerLength = (engine: DbEngine, width: string): string => (engine === "mysql" ? width : "");

export function isIntegerType(dataType: string): boolean {
  if (!dataType) return false;
  const base = dataType.toUpperCase().split("(")[0].trim().split(/\s+/)[0];
  return INTEGER_TYPES.includes(base);
}

export type PkPresetType = "id_autoincrement" | "uuid" | "code";

export interface PkPreset {
  id: PkPresetType;
  label: string;
  description: string;
  badge: string;
  createColumn: (engine: DbEngine) => Omit<ColumnDefinition, "id">;
}

export const PRIMARY_KEY_PRESETS: PkPreset[] = [
  {
    id: "id_autoincrement",
    label: "ID Autoincremental",
    description: "Estándar relacional recomendado (BIGINT / INTEGER AUTO_INCREMENT)",
    badge: "1 Clic",
    createColumn: (engine: DbEngine) => ({
      name: engine === "oracle" || engine === "firebird" ? "ID" : "id",
      ...autoIncrementType(engine),
      isPrimaryKey: true,
      isAutoIncrement: true,
      isNullable: false,
      isUnique: false,
      defaultValue: "",
      comment: i18n.t("schema:createTable.presets.id_autoincrement.comment"),
    }),
  },
  {
    id: "uuid",
    label: "UUID v4",
    description: "Identificador universal distribuido de 36 caracteres",
    badge: "Universal",
    createColumn: (engine: DbEngine) => ({
      name: engine === "oracle" || engine === "firebird" ? "UUID" : "uuid",
      // PostgreSQL has a native type and generator (gen_random_uuid, PostgreSQL 13+);
      // Oracle keeps the 16 bytes of SYS_GUID(); Firebird uses CHAR(36) + UUID_TO_CHAR(GEN_UUID()).
      dataType:
        engine === "sqlite"
          ? "TEXT"
          : engine === "postgres" || engine === "duckdb"
            ? "UUID"
            : engine === "oracle"
              ? "RAW"
              : engine === "sqlserver"
                ? "UNIQUEIDENTIFIER"
                : "CHAR",
      length: engine === "mysql" || engine === "firebird" ? "36" : engine === "oracle" ? "16" : "",
      isPrimaryKey: true,
      isAutoIncrement: false,
      isNullable: false,
      isUnique: false,
      defaultValue:
        engine === "postgres" || engine === "duckdb"
          ? "gen_random_uuid()"
          : engine === "oracle"
            ? "SYS_GUID()"
            : engine === "firebird"
              ? "UUID_TO_CHAR(GEN_UUID())"
              : engine === "sqlserver"
                ? "NEWID()"
                : "",
      comment: i18n.t("schema:createTable.presets.uuid.comment"),
    }),
  },
  {
    id: "code",
    label: "Código de Negocio",
    description: "Clave alfanumérica única de catálogo o negocio",
    badge: "Negocio",
    createColumn: (engine: DbEngine) => ({
      name: (() => {
        const base = i18n.t("schema:createTable.presets.code.columnName");
        return engine === "oracle" || engine === "firebird" ? base.toUpperCase() : base;
      })(),
      dataType: engine === "oracle" ? "VARCHAR2" : engine === "sqlserver" ? "NVARCHAR" : "VARCHAR",
      length: engine === "duckdb" ? "" : "50",
      isPrimaryKey: true,
      isAutoIncrement: false,
      isNullable: false,
      isUnique: false,
      defaultValue: "",
      comment: i18n.t("schema:createTable.presets.code.comment"),
    }),
  },
];

/** What the rest of the table looks like, so the sync never builds invalid keys. */
export interface ColumnSyncContext {
  /** Primary key columns other than the one being edited. */
  otherPrimaryKeys: number;
  /** Whether another column is already auto-increment. */
  otherAutoIncrement: boolean;
}

const NO_OTHER_COLUMNS: ColumnSyncContext = { otherPrimaryKeys: 0, otherAutoIncrement: false };

/** Type of a new auto-increment key (Oracle: `NUMBER(19)` identity; Firebird: `BIGINT`). */
function autoIncrementType(engine: DbEngine): { dataType: string; length: string } {
  if (engine === "sqlite") return { dataType: "INTEGER", length: "" };
  if (engine === "oracle") return { dataType: "NUMBER", length: "19" };
  return { dataType: "BIGINT", length: integerLength(engine, "20") };
}

type StarterType = { dataType: string; length: string };

/** Types of the columns a new table starts with, all from the engine's own list. */
export function starterColumnTypes(engine: DbEngine): Record<"id" | "name" | "status" | "created", StarterType> {
  const type = (dataType: string, length = ""): StarterType => ({ dataType, length });
  const id = autoIncrementType(engine);
  switch (engine) {
    case "sqlite":
      return { id, name: type("VARCHAR", "150"), status: type("INTEGER"), created: type("DATETIME") };
    case "oracle":
      return { id, name: type("VARCHAR2", "150"), status: type("NUMBER", "1"), created: type("TIMESTAMP") };
    case "sqlserver":
      return { id, name: type("NVARCHAR", "150"), status: type("TINYINT"), created: type("DATETIME2") };
    case "duckdb":
      return { id, name: type("VARCHAR"), status: type("SMALLINT"), created: type("TIMESTAMP") };
    case "postgres":
    case "firebird":
      return { id, name: type("VARCHAR", "150"), status: type("SMALLINT"), created: type("TIMESTAMP") };
    default:
      return { id, name: type("VARCHAR", "150"), status: type("TINYINT", "1"), created: type("TIMESTAMP") };
  }
}

/** SQLite only autoincrements an `INTEGER PRIMARY KEY` row id; Oracle identities are numbers. */
function canAutoIncrement(dataType: string, engine: DbEngine): boolean {
  if (engine === "sqlite") return dataType.trim().toUpperCase() === "INTEGER";
  if (engine === "oracle") return ["NUMBER", "INTEGER", "INT", "SMALLINT"].includes(dataType.trim().toUpperCase());
  if (engine === "firebird") return ["INTEGER", "INT", "BIGINT", "SMALLINT", "INT128"].includes(dataType.trim().toUpperCase());
  return isIntegerType(dataType);
}

/**
 * Bidirectional synchronization of column attributes:
 * - Marking PK unchecks Nullable, and enables Auto-increment only when the column
 *   would be the single integer key and no other column is auto-increment.
 * - Marking Auto-increment ensures an integer type, checks PK and unchecks Nullable.
 * - Changing dataType to a type that cannot autoincrement disables Auto-increment
 *   (it never re-enables it, so a manual choice sticks).
 */
export function synchronizeColumnAttributes<
  T extends {
    dataType: string;
    length?: string;
    isPrimaryKey?: boolean;
    isAutoIncrement?: boolean;
    isNullable?: boolean;
  },
>(
  current: T,
  changed: Partial<T>,
  engine: DbEngine = "mysql",
  context: ColumnSyncContext = NO_OTHER_COLUMNS,
): T {
  const next: T = { ...current, ...changed };

  if (changed.dataType !== undefined && !canAutoIncrement(next.dataType, engine)) {
    next.isAutoIncrement = false;
  }

  if (changed.isAutoIncrement !== undefined && changed.isAutoIncrement) {
    next.isPrimaryKey = true;
    next.isNullable = false;
    if (!canAutoIncrement(next.dataType, engine)) {
      Object.assign(next, autoIncrementType(engine));
    }
  }

  if (changed.isPrimaryKey !== undefined) {
    if (changed.isPrimaryKey) {
      next.isNullable = false;
      const isSoleKey = context.otherPrimaryKeys === 0 && !context.otherAutoIncrement;
      if (isSoleKey && canAutoIncrement(next.dataType, engine)) {
        next.isAutoIncrement = true;
      }
    } else {
      next.isAutoIncrement = false;
    }
  }

  if (next.isPrimaryKey || next.isAutoIncrement) {
    next.isNullable = false;
  }

  return next;
}

/**
 * Applies `changed` to column `id` and keeps the whole table valid: only one
 * auto-increment column, and in SQLite an auto-increment column is the only key.
 */
export function updateColumnInTable<
  T extends {
    id: string;
    dataType: string;
    length?: string;
    isPrimaryKey?: boolean;
    isAutoIncrement?: boolean;
    isNullable?: boolean;
  },
>(columns: T[], id: string, changed: Partial<T>, engine: DbEngine = "mysql"): T[] {
  const others = columns.filter((c) => c.id !== id);
  const context: ColumnSyncContext = {
    otherPrimaryKeys: others.filter((c) => c.isPrimaryKey).length,
    otherAutoIncrement: others.some((c) => c.isAutoIncrement),
  };
  const updated = columns.map((c) =>
    c.id === id ? synchronizeColumnAttributes(c, changed, engine, context) : c,
  );
  const target = updated.find((c) => c.id === id);
  if (!target) return updated;

  return updated.map((c) => {
    if (c.id === id) return c;
    let other = c;
    // A table has at most one auto-increment column.
    if (target.isAutoIncrement && other.isAutoIncrement) {
      other = { ...other, isAutoIncrement: false };
    }
    // A key that becomes composite cannot stay auto-increment.
    if (target.isPrimaryKey && other.isPrimaryKey && other.isAutoIncrement) {
      other = { ...other, isAutoIncrement: false };
    }
    // SQLite: AUTOINCREMENT only exists on a single-column INTEGER PRIMARY KEY.
    if (engine === "sqlite" && target.isAutoIncrement && other.isPrimaryKey) {
      other = { ...other, isPrimaryKey: false };
    }
    return other;
  });
}

/** Prepends `column` as the table's only primary key (drops keys and AI elsewhere). */
export function prependPrimaryKeyColumn<
  T extends { name: string; isPrimaryKey?: boolean; isAutoIncrement?: boolean },
>(columns: T[], column: T): T[] {
  const others = columns.map((c) =>
    c.isPrimaryKey || c.isAutoIncrement ? { ...c, isPrimaryKey: false, isAutoIncrement: false } : c,
  );
  return [column, ...others];
}

/** First free name among `base`, `base_1`, `base_2`… (case-insensitive). */
export function uniqueColumnName(base: string, existing: string[]): string {
  const taken = new Set(existing.map((n) => n.trim().toLowerCase()));
  if (!taken.has(base.toLowerCase())) return base;
  let i = 1;
  while (taken.has(`${base}_${i}`.toLowerCase())) i++;
  return `${base}_${i}`;
}

/** Default length for a type picked in a column dialog; never carries over the old one. */
export function defaultLengthFor(dataType: string, engine: DbEngine = "mysql"): string {
  const upper = dataType.toUpperCase();
  // DuckDB accepts the length of a text, but does not keep or enforce it.
  if (engine === "duckdb" && upper !== "DECIMAL") return "";
  if (engine !== "mysql" && ["INT", "BIGINT", "TINYINT"].includes(upper)) return "";
  if (engine === "postgres" && upper === "NUMERIC") return "10,2";
  switch (upper) {
    case "VARCHAR":
      return "255";
    case "CHAR":
      return "36";
    case "INT":
      return "11";
    case "BIGINT":
      return "20";
    case "DECIMAL":
      return "10,2";
    case "TINYINT":
      return "1";
    default:
      return "";
  }
}

/**
 * Whether an imported header names the row identifier. Only whole names count:
 * a substring match would turn "ciudad" or "rapidez" into a primary key.
 */
export function isPrimaryKeyHeader(name: string): boolean {
  return /^(id|codigo|code|clave)$/.test(name.trim().toLowerCase());
}
