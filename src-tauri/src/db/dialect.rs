use serde_json::Value;

use super::error::PyroError;
use super::models::CreateIndexRequest;
use super::sql_utils::{self, validate_identifier};

/// SQL syntax that differs between engines. Services build statements through
/// the session's dialect instead of branching on the engine.
pub trait Dialect: Send + Sync {
    fn quote_identifier(&self, name: &str) -> Result<String, PyroError>;

    /// Quotes `name` without validating it, for DDL built from a design model
    /// whose names were already checked.
    fn quote_name(&self, name: &str) -> String;

    /// What table and column DDL the engine accepts.
    fn ddl(&self) -> &'static DdlRules;

    /// Character that delimits quoted identifiers.
    fn identifier_quote(&self) -> char;

    /// Session statement that turns foreign key checks on or off.
    fn foreign_key_checks(&self, enabled: bool) -> &'static str;

    /// Session statements that relax checks for a bulk load (restore). By
    /// default only foreign keys.
    fn bulk_load_checks(&self, enabled: bool) -> &'static str {
        self.foreign_key_checks(enabled)
    }

    fn string_literal(&self, text: &str) -> String;

    /// Binary hexadecimal literal for the engine (`0xABCD` in MySQL, `X'ABCD'` in SQLite).
    fn hex_literal(&self, hex: &str) -> String {
        if hex.is_empty() {
            "''".to_string()
        } else {
            format!("0x{hex}")
        }
    }

    /// Uppercase hexadecimal text of a binary column (`HEX()` in MySQL and SQLite).
    fn hex_expression(&self, quoted_column: &str) -> String {
        format!("HEX({quoted_column})")
    }

    /// Statement that moves the sequence behind `column` past the rows copied
    /// with explicit ids; `None` where auto-increment follows the data itself.
    fn sync_sequence(&self, _table_ref: &str, _column: &str) -> Option<String> {
        None
    }

    /// Statement that opens an explicit transaction.
    fn begin_transaction(&self) -> &'static str;

    /// Clause appended to single-row `UPDATE`/`DELETE` statements.
    /// Row window of a query: ` LIMIT n OFFSET m` in most engines.
    fn page_clause(&self, limit: u64, offset: u64) -> String {
        if offset == 0 {
            format!(" LIMIT {limit}")
        } else {
            format!(" LIMIT {limit} OFFSET {offset}")
        }
    }

    /// Whether `(a, b) > (x, y)` works. Oracle and Firebird have no row-value
    /// ordering comparisons.
    fn row_value_comparison(&self) -> bool {
        true
    }

    /// Comparison of a quoted column with a value by text, for types
    /// without an `=` operator (PostgreSQL `json`, Oracle `CLOB`).
    fn text_equals(&self, quoted_column: &str, value: &str) -> String {
        format!("{quoted_column}::text = {value}")
    }

    /// Hidden row address (`ctid`, `ROWID`) and the clause that keeps one
    /// row of a subquery, to narrow an edit of a table to a single row.
    fn row_locator(&self) -> Option<(&'static str, &'static str)> {
        None
    }

    fn single_row_limit(&self) -> &'static str;

    fn truncate_table(&self, table_ref: &str) -> String;

    fn insert_ignore(&self) -> &'static str;

    /// Upsert suffix that overwrites `columns` with the incoming row.
    fn upsert_suffix(&self, quoted_columns: &[String], quoted_key_columns: &[String]) -> String;

    /// Engines without an upsert suffix (Firebird, Oracle, SQL Server) import
    /// keyed rows with a one-row `MERGE … USING <this table>`: the one-row
    /// table to merge from (`RDB$DATABASE`, `dual`, a one-row derived table).
    fn keyed_merge_source(&self) -> Option<&'static str> {
        None
    }

    /// SQL Server: text to put before and after an `INSERT`/`MERGE` into
    /// `table_ref` naming `column_names`, so explicit values for an identity
    /// column are accepted (`IDENTITY_INSERT`). `None`: nothing to add.
    fn explicit_identity_wrapper(
        &self,
        _table_ref: &str,
        _column_names: &[String],
    ) -> Option<(String, String)> {
        None
    }

    fn create_index(&self, req: &CreateIndexRequest) -> Result<String, PyroError>;

    fn drop_index(
        &self,
        schema: Option<&str>,
        table: &str,
        index: &str,
    ) -> Result<String, PyroError>;

    fn rename_table(
        &self,
        schema: Option<&str>,
        table: &str,
        new_name: &str,
    ) -> Result<String, PyroError>;

    /// `schema.table`, or just `table` when no schema is given.
    fn qualify_table(&self, schema: Option<&str>, table: &str) -> Result<String, PyroError> {
        let table = self.quote_identifier(table)?;
        match non_blank(schema) {
            Some(schema) => Ok(format!("{}.{table}", self.quote_identifier(schema)?)),
            None => Ok(table),
        }
    }

    /// Escaped literal for transports without bound parameters.
    fn value_literal(&self, value: &Value) -> String {
        match value {
            Value::Null => "NULL".into(),
            Value::Bool(flag) => if *flag { "1" } else { "0" }.into(),
            Value::Number(number) => number.to_string(),
            Value::String(text) => self.string_literal(text),
            other => self.string_literal(&other.to_string()),
        }
    }
}

pub fn non_blank(name: Option<&str>) -> Option<&str> {
    name.map(str::trim).filter(|name| !name.is_empty())
}

/// How a column is renamed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColumnRename {
    /// `CHANGE COLUMN old <full new definition>` (MariaDB/MySQL).
    ChangeColumn,
    /// `RENAME COLUMN old TO new`.
    RenameColumn,
    /// `ALTER COLUMN old TO new` (Firebird).
    AlterColumnTo,
    /// `EXEC sp_rename N'schema.table.old', N'new', N'COLUMN'` (SQL Server).
    SpRename,
}

/// How a table whose columns, keys or foreign keys change is altered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlterStrategy {
    /// `ALTER TABLE` statements on the existing table.
    InPlace,
    /// Create a new table, copy the rows and swap it in (SQLite).
    RebuildTable,
}

/// Table and column DDL that differs between engines. The schema designer,
/// the column editor and schema comparison read these rules instead of
/// branching on the engine.
#[derive(Debug, PartialEq, Eq)]
pub struct DdlRules {
    /// `CHARACTER SET` / `COLLATE` on columns, and collations read back.
    pub column_charset: bool,
    /// `ON UPDATE <expr>` on columns.
    pub on_update: bool,
    /// `COMMENT '…'` inside the column definition.
    pub inline_column_comments: bool,
    /// Generated (virtual/stored) columns are read back from the catalog.
    pub generated_columns: bool,
    /// Clause appended to an auto-increment column.
    pub auto_increment: &'static str,
    /// The auto-increment clause already declares the primary key, so the
    /// table gets no separate `PRIMARY KEY (…)` line.
    pub auto_increment_is_primary_key: bool,
    /// Text after the closing parenthesis of `CREATE TABLE`.
    pub create_table_options: &'static str,
    pub alter_strategy: AlterStrategy,
    pub column_rename: ColumnRename,
    /// Catalog defaults are always the expression as written (SQLite), so
    /// they are never re-quoted as string literals.
    pub defaults_verbatim: bool,
    /// Index names are unique per schema, not per table (SQLite, PostgreSQL).
    pub index_names_per_schema: bool,
    /// `CREATE OR REPLACE VIEW` is available.
    pub create_or_replace_view: bool,
    /// `FIRST` / `AFTER col` when adding a column.
    pub column_position: bool,
    pub modify_column: ModifyColumn,
    /// Clause that drops a foreign key from `ALTER TABLE`.
    pub drop_foreign_key: &'static str,
    /// DDL runs inside a transaction, so a migration is all or nothing.
    pub transactional_ddl: bool,
    /// Clause that adds a column to `ALTER TABLE` (`ADD COLUMN`, Oracle `ADD`).
    pub add_column: &'static str,
    /// `DEFAULT` / identity come before `NULL` / `NOT NULL` (Oracle requires it).
    pub null_after_default: bool,
    /// Foreign keys take `ON UPDATE` (Oracle has none, and only
    /// `ON DELETE CASCADE` / `SET NULL`).
    pub foreign_key_on_update: bool,
    /// Several clauses in one `ALTER TABLE` (`DROP PRIMARY KEY, ADD ...`).
    pub combined_alter_clauses: bool,
    /// Suffix of `DROP TABLE` from the tree (Oracle `CASCADE CONSTRAINTS`).
    pub drop_table_suffix: &'static str,
    /// `INSERT ... VALUES (...), (...)` (Oracle before 23ai: `INSERT ALL`).
    pub multi_row_values: bool,
}

/// How an existing column is changed in place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModifyColumn {
    /// `MODIFY COLUMN <full definition>` (MariaDB/MySQL).
    Modify,
    /// One `ALTER COLUMN` per changed attribute (`TYPE`, `SET NOT NULL`,
    /// `SET DEFAULT`, identity) plus `COMMENT ON COLUMN` (PostgreSQL).
    AlterParts,
    /// `MODIFY (col type DEFAULT … NULL)` with only what changed, plus
    /// `COMMENT ON COLUMN` (Oracle: restating the current nullability fails).
    Parenthesized,
    /// `ALTER COLUMN col type NULL|NOT NULL` restating type and nullability,
    /// with the default as a separate `DEFAULT … FOR col` constraint and
    /// comments as `MS_Description` extended properties (SQL Server).
    TSql,
}

pub static MYSQL_DDL: DdlRules = DdlRules {
    column_charset: true,
    on_update: true,
    inline_column_comments: true,
    generated_columns: true,
    auto_increment: " AUTO_INCREMENT",
    auto_increment_is_primary_key: false,
    create_table_options: " ENGINE=InnoDB",
    alter_strategy: AlterStrategy::InPlace,
    column_rename: ColumnRename::ChangeColumn,
    defaults_verbatim: false,
    index_names_per_schema: false,
    create_or_replace_view: true,
    column_position: true,
    modify_column: ModifyColumn::Modify,
    drop_foreign_key: "DROP FOREIGN KEY",
    transactional_ddl: false,
    add_column: "ADD COLUMN",
    null_after_default: false,
    foreign_key_on_update: true,
    combined_alter_clauses: true,
    drop_table_suffix: "",
    multi_row_values: true,
};

pub static SQLITE_DDL: DdlRules = DdlRules {
    column_charset: false,
    on_update: false,
    inline_column_comments: false,
    generated_columns: false,
    auto_increment: " PRIMARY KEY AUTOINCREMENT",
    auto_increment_is_primary_key: true,
    create_table_options: "",
    alter_strategy: AlterStrategy::RebuildTable,
    column_rename: ColumnRename::RenameColumn,
    defaults_verbatim: true,
    index_names_per_schema: true,
    create_or_replace_view: false,
    // Tables are rebuilt: these are not used.
    column_position: false,
    modify_column: ModifyColumn::Modify,
    drop_foreign_key: "DROP FOREIGN KEY",
    transactional_ddl: false,
    add_column: "ADD COLUMN",
    null_after_default: false,
    foreign_key_on_update: true,
    combined_alter_clauses: false,
    drop_table_suffix: "",
    multi_row_values: true,
};

/// DuckDB. Existing tables change through `duckdb::design`, which does not
/// use the rules of `ALTER TABLE`.
pub static DUCKDB_DDL: DdlRules = DdlRules {
    column_charset: false,
    on_update: false,
    inline_column_comments: false,
    generated_columns: true,
    // A sequence in the default of the column.
    auto_increment: "",
    auto_increment_is_primary_key: false,
    create_table_options: "",
    alter_strategy: AlterStrategy::InPlace,
    column_rename: ColumnRename::RenameColumn,
    defaults_verbatim: true,
    index_names_per_schema: true,
    create_or_replace_view: true,
    column_position: false,
    modify_column: ModifyColumn::AlterParts,
    drop_foreign_key: "DROP CONSTRAINT",
    transactional_ddl: true,
    add_column: "ADD COLUMN",
    null_after_default: true,
    foreign_key_on_update: false,
    combined_alter_clauses: false,
    drop_table_suffix: "",
    multi_row_values: true,
};

pub static POSTGRES_DDL: DdlRules = DdlRules {
    column_charset: false,
    on_update: false,
    // PostgreSQL uses separate `COMMENT ON COLUMN` statements.
    inline_column_comments: false,
    generated_columns: true,
    auto_increment: " GENERATED BY DEFAULT AS IDENTITY",
    auto_increment_is_primary_key: false,
    create_table_options: "",
    alter_strategy: AlterStrategy::InPlace,
    column_rename: ColumnRename::RenameColumn,
    defaults_verbatim: false,
    index_names_per_schema: true,
    create_or_replace_view: true,
    column_position: false,
    modify_column: ModifyColumn::AlterParts,
    drop_foreign_key: "DROP CONSTRAINT",
    transactional_ddl: true,
    add_column: "ADD COLUMN",
    null_after_default: false,
    foreign_key_on_update: true,
    combined_alter_clauses: true,
    drop_table_suffix: "",
    multi_row_values: true,
};

/// Oracle.
pub static ORACLE_DDL: DdlRules = DdlRules {
    column_charset: false,
    on_update: false,
    // `COMMENT ON COLUMN` statements.
    inline_column_comments: false,
    generated_columns: true,
    auto_increment: " GENERATED BY DEFAULT AS IDENTITY",
    auto_increment_is_primary_key: false,
    create_table_options: "",
    alter_strategy: AlterStrategy::InPlace,
    column_rename: ColumnRename::RenameColumn,
    defaults_verbatim: false,
    index_names_per_schema: true,
    create_or_replace_view: true,
    column_position: false,
    modify_column: ModifyColumn::Parenthesized,
    drop_foreign_key: "DROP CONSTRAINT",
    // Every DDL statement commits on its own.
    transactional_ddl: false,
    add_column: "ADD",
    null_after_default: true,
    foreign_key_on_update: false,
    combined_alter_clauses: false,
    // Foreign keys of other tables go with it, as the designer drops them.
    drop_table_suffix: " CASCADE CONSTRAINTS",
    multi_row_values: false,
};

pub static FIREBIRD_DDL: DdlRules = DdlRules {
    column_charset: false,
    on_update: false,
    inline_column_comments: false,
    generated_columns: true,
    auto_increment: " GENERATED BY DEFAULT AS IDENTITY",
    auto_increment_is_primary_key: false,
    create_table_options: "",
    alter_strategy: AlterStrategy::InPlace,
    column_rename: ColumnRename::AlterColumnTo,
    defaults_verbatim: false,
    index_names_per_schema: true,
    create_or_replace_view: true,
    column_position: false,
    modify_column: ModifyColumn::AlterParts,
    drop_foreign_key: "DROP CONSTRAINT",
    // D6: DDL is transactional in Firebird, with commit before moving data.
    transactional_ddl: true,
    add_column: "ADD",
    null_after_default: true,
    foreign_key_on_update: true,
    combined_alter_clauses: false,
    drop_table_suffix: "",
    multi_row_values: false,
};

pub static SQLSERVER_DDL: DdlRules = DdlRules {
    column_charset: false,
    on_update: false,
    inline_column_comments: false,
    generated_columns: true,
    auto_increment: " IDENTITY(1,1)",
    auto_increment_is_primary_key: false,
    create_table_options: "",
    alter_strategy: AlterStrategy::InPlace,
    column_rename: ColumnRename::SpRename,
    defaults_verbatim: false,
    index_names_per_schema: false,
    create_or_replace_view: true,
    column_position: false,
    modify_column: ModifyColumn::TSql,
    drop_foreign_key: "DROP CONSTRAINT",
    transactional_ddl: true,
    add_column: "ADD",
    null_after_default: false,
    foreign_key_on_update: true,
    combined_alter_clauses: false,
    drop_table_suffix: "",
    multi_row_values: true,
};

pub struct MySqlDialect;
pub struct SqliteDialect;
pub struct PostgresDialect;
pub struct OracleDialect;
pub struct FirebirdDialect;
pub struct SqlServerDialect;
pub struct DuckDbDialect;

pub static MYSQL_DIALECT: MySqlDialect = MySqlDialect;
pub static SQLITE_DIALECT: SqliteDialect = SqliteDialect;
pub static POSTGRES_DIALECT: PostgresDialect = PostgresDialect;
pub static ORACLE_DIALECT: OracleDialect = OracleDialect;
pub static FIREBIRD_DIALECT: FirebirdDialect = FirebirdDialect;
pub static SQLSERVER_DIALECT: SqlServerDialect = SqlServerDialect;
pub static DUCKDB_DIALECT: DuckDbDialect = DuckDbDialect;

impl Dialect for MySqlDialect {
    fn quote_name(&self, name: &str) -> String {
        sql_utils::quote_ident_mysql(name)
    }

    fn ddl(&self) -> &'static DdlRules {
        &MYSQL_DDL
    }

    fn identifier_quote(&self) -> char {
        '`'
    }

    fn foreign_key_checks(&self, enabled: bool) -> &'static str {
        if enabled {
            "SET FOREIGN_KEY_CHECKS = 1"
        } else {
            "SET FOREIGN_KEY_CHECKS = 0"
        }
    }

    fn bulk_load_checks(&self, enabled: bool) -> &'static str {
        if enabled {
            "SET FOREIGN_KEY_CHECKS = 1; SET UNIQUE_CHECKS = 1;"
        } else {
            "SET FOREIGN_KEY_CHECKS = 0; SET UNIQUE_CHECKS = 0;"
        }
    }

    fn quote_identifier(&self, name: &str) -> Result<String, PyroError> {
        sql_utils::quote_identifier(name)
    }

    fn string_literal(&self, text: &str) -> String {
        format!("'{}'", sql_utils::escape_sql_string(text))
    }

    fn begin_transaction(&self) -> &'static str {
        "START TRANSACTION"
    }

    fn single_row_limit(&self) -> &'static str {
        " LIMIT 1"
    }

    fn truncate_table(&self, table_ref: &str) -> String {
        format!("TRUNCATE TABLE {table_ref};")
    }

    fn insert_ignore(&self) -> &'static str {
        "INSERT IGNORE INTO"
    }

    fn upsert_suffix(&self, quoted_columns: &[String], _quoted_key_columns: &[String]) -> String {
        let updates = quoted_columns
            .iter()
            .map(|column| format!("{column} = VALUES({column})"))
            .collect::<Vec<_>>()
            .join(", ");
        format!(" ON DUPLICATE KEY UPDATE {updates}")
    }

    fn create_index(&self, req: &CreateIndexRequest) -> Result<String, PyroError> {
        let table_ref = self.qualify_table(Some(&req.database), &req.table)?;
        let name = self.quote_identifier(&req.index_name)?;
        let columns = quoted_index_columns(self, &req.columns)?;
        let keyword = match req.index_type.to_uppercase().as_str() {
            "UNIQUE" => "UNIQUE INDEX",
            "FULLTEXT" => "FULLTEXT INDEX",
            "SPATIAL" => "SPATIAL INDEX",
            _ => "INDEX",
        };
        let comment = req
            .comment
            .as_deref()
            .filter(|comment| !comment.is_empty())
            .map(|comment| format!(" COMMENT {}", self.string_literal(comment)))
            .unwrap_or_default();
        Ok(format!(
            "ALTER TABLE {table_ref} ADD {keyword} {name} ({columns}){comment};"
        ))
    }

    fn drop_index(
        &self,
        schema: Option<&str>,
        table: &str,
        index: &str,
    ) -> Result<String, PyroError> {
        let table_ref = self.qualify_table(schema, table)?;
        if index == "PRIMARY" {
            return Ok(format!("ALTER TABLE {table_ref} DROP PRIMARY KEY;"));
        }
        let index = self.quote_identifier(index)?;
        Ok(format!("ALTER TABLE {table_ref} DROP INDEX {index};"))
    }

    fn rename_table(
        &self,
        schema: Option<&str>,
        table: &str,
        new_name: &str,
    ) -> Result<String, PyroError> {
        Ok(format!(
            "RENAME TABLE {} TO {};",
            self.qualify_table(schema, table)?,
            self.qualify_table(schema, new_name)?
        ))
    }
}

impl Dialect for SqliteDialect {
    fn quote_name(&self, name: &str) -> String {
        format!("\"{}\"", name.replace('"', "\"\""))
    }

    fn ddl(&self) -> &'static DdlRules {
        &SQLITE_DDL
    }

    fn identifier_quote(&self) -> char {
        '"'
    }

    fn foreign_key_checks(&self, enabled: bool) -> &'static str {
        if enabled {
            "PRAGMA foreign_keys = ON"
        } else {
            "PRAGMA foreign_keys = OFF"
        }
    }

    fn bulk_load_checks(&self, enabled: bool) -> &'static str {
        if enabled {
            "PRAGMA foreign_keys = ON;"
        } else {
            "PRAGMA foreign_keys = OFF;"
        }
    }

    fn quote_identifier(&self, name: &str) -> Result<String, PyroError> {
        validate_identifier(name)?;
        Ok(format!("\"{}\"", name.trim().replace('"', "\"\"")))
    }

    /// SQLite has no backslash escapes: only quotes are doubled.
    fn string_literal(&self, text: &str) -> String {
        format!("'{}'", text.replace('\'', "''"))
    }

    fn hex_literal(&self, hex: &str) -> String {
        if hex.is_empty() {
            "X''".to_string()
        } else if hex.len() % 2 != 0 {
            format!("X'0{hex}'")
        } else {
            format!("X'{hex}'")
        }
    }

    /// SQLite's `HEX(NULL)` returns `''` instead of `NULL`, so guard NULL explicitly.
    fn hex_expression(&self, quoted_column: &str) -> String {
        format!("CASE WHEN {quoted_column} IS NULL THEN NULL ELSE HEX({quoted_column}) END")
    }

    fn begin_transaction(&self) -> &'static str {
        "BEGIN"
    }

    /// `UPDATE … LIMIT` needs a compile-time option SQLite builds usually lack;
    /// rows are already identified by primary key or `rowid`.
    fn single_row_limit(&self) -> &'static str {
        ""
    }

    fn truncate_table(&self, table_ref: &str) -> String {
        format!("DELETE FROM {table_ref};")
    }

    fn insert_ignore(&self) -> &'static str {
        "INSERT OR IGNORE INTO"
    }

    fn upsert_suffix(&self, quoted_columns: &[String], quoted_key_columns: &[String]) -> String {
        if quoted_key_columns.is_empty() {
            return " ON CONFLICT DO NOTHING".to_string();
        }
        let conflict_target = quoted_key_columns.join(", ");
        let updates = quoted_columns
            .iter()
            .filter(|column| !quoted_key_columns.contains(column))
            .map(|column| format!("{column} = excluded.{column}"))
            .collect::<Vec<_>>()
            .join(", ");
        if updates.is_empty() {
            format!(" ON CONFLICT ({conflict_target}) DO NOTHING")
        } else {
            format!(" ON CONFLICT ({conflict_target}) DO UPDATE SET {updates}")
        }
    }

    /// The schema prefixes the index name; the table is never qualified.
    fn create_index(&self, req: &CreateIndexRequest) -> Result<String, PyroError> {
        let keyword = match req.index_type.to_uppercase().as_str() {
            "UNIQUE" => "UNIQUE INDEX",
            "INDEX" | "BTREE" | "" => "INDEX",
            other => {
                return Err(PyroError::InvalidOperation(crate::tr!(
                    "db.dialect.__1",
                    other = other
                )))
            }
        };
        let name = self.qualify_table(Some(&req.database), &req.index_name)?;
        let table = self.quote_identifier(&req.table)?;
        let columns = quoted_index_columns(self, &req.columns)?;
        Ok(format!("CREATE {keyword} {name} ON {table} ({columns});"))
    }

    fn drop_index(
        &self,
        schema: Option<&str>,
        _table: &str,
        index: &str,
    ) -> Result<String, PyroError> {
        if index == "PRIMARY" {
            return Err(PyroError::InvalidOperation(
                crate::tr!("db.dialect.__2").into(),
            ));
        }
        Ok(format!(
            "DROP INDEX {};",
            self.qualify_table(schema, index)?
        ))
    }

    /// The new name is never qualified: the table stays in its schema.
    fn rename_table(
        &self,
        schema: Option<&str>,
        table: &str,
        new_name: &str,
    ) -> Result<String, PyroError> {
        Ok(format!(
            "ALTER TABLE {} RENAME TO {};",
            self.qualify_table(schema, table)?,
            self.quote_identifier(new_name)?
        ))
    }
}

impl Dialect for PostgresDialect {
    fn row_locator(&self) -> Option<(&'static str, &'static str)> {
        Some(("ctid", " LIMIT 1"))
    }

    fn quote_name(&self, name: &str) -> String {
        format!("\"{}\"", name.replace('"', "\"\""))
    }

    fn ddl(&self) -> &'static DdlRules {
        &POSTGRES_DDL
    }

    fn identifier_quote(&self) -> char {
        '"'
    }

    /// Triggers that enforce foreign keys can only be disabled by a
    /// superuser; `replica` skips them for the session.
    fn foreign_key_checks(&self, enabled: bool) -> &'static str {
        if enabled {
            "SET session_replication_role = DEFAULT"
        } else {
            "SET session_replication_role = replica"
        }
    }

    fn quote_identifier(&self, name: &str) -> Result<String, PyroError> {
        validate_identifier(name)?;
        Ok(format!("\"{}\"", name.trim().replace('"', "\"\"")))
    }

    /// Sessions run with `standard_conforming_strings = on`: backslashes are
    /// literal and only quotes are doubled.
    fn string_literal(&self, text: &str) -> String {
        format!("'{}'", text.replace('\0', "").replace('\'', "''"))
    }

    fn hex_literal(&self, hex: &str) -> String {
        if !hex.len().is_multiple_of(2) {
            format!("'\\x0{hex}'::bytea")
        } else {
            format!("'\\x{hex}'::bytea")
        }
    }

    fn hex_expression(&self, quoted_column: &str) -> String {
        format!("upper(encode({quoted_column}, 'hex'))")
    }

    /// Identity and serial columns keep their own counter; the cast lets keys
    /// without a sequence parse (`HAVING` skips them before it runs).
    fn sync_sequence(&self, table_ref: &str, column: &str) -> Option<String> {
        let sequence = format!(
            "pg_get_serial_sequence({}, {})",
            self.string_literal(table_ref),
            self.string_literal(column)
        );
        let column_ref = self.quote_name(column);
        Some(format!(
            "SELECT setval({sequence}, max({column_ref})::bigint) FROM {table_ref} \
             HAVING {sequence} IS NOT NULL AND max({column_ref}) IS NOT NULL"
        ))
    }

    fn begin_transaction(&self) -> &'static str {
        "BEGIN"
    }

    /// Rows are identified by their primary key; `UPDATE … LIMIT` does not exist.
    fn single_row_limit(&self) -> &'static str {
        ""
    }

    fn truncate_table(&self, table_ref: &str) -> String {
        format!("TRUNCATE TABLE {table_ref};")
    }

    /// Completed by `upsert_suffix` with `ON CONFLICT DO NOTHING`.
    fn insert_ignore(&self) -> &'static str {
        "INSERT INTO"
    }

    fn upsert_suffix(&self, quoted_columns: &[String], quoted_key_columns: &[String]) -> String {
        SQLITE_DIALECT.upsert_suffix(quoted_columns, quoted_key_columns)
    }

    /// Index names live in the schema of their table.
    fn create_index(&self, req: &CreateIndexRequest) -> Result<String, PyroError> {
        let (keyword, method) = match req.index_type.to_uppercase().as_str() {
            "UNIQUE" => ("UNIQUE INDEX", ""),
            "INDEX" | "BTREE" | "" => ("INDEX", ""),
            "HASH" => ("INDEX", " USING hash"),
            "GIN" | "FULLTEXT" => ("INDEX", " USING gin"),
            "GIST" | "SPATIAL" => ("INDEX", " USING gist"),
            "BRIN" => ("INDEX", " USING brin"),
            other => {
                return Err(PyroError::InvalidOperation(crate::tr!(
                    "db.dialect.__3",
                    other = other
                )))
            }
        };
        let table_ref = self.qualify_table(Some(&req.database), &req.table)?;
        let name = self.quote_identifier(&req.index_name)?;
        let columns = quoted_index_columns(self, &req.columns)?;
        let mut sql = format!("CREATE {keyword} {name} ON {table_ref}{method} ({columns});");
        if let Some(comment) = req.comment.as_deref().filter(|c| !c.is_empty()) {
            let qualified_name = self.qualify_table(Some(&req.database), &req.index_name)?;
            sql.push_str(&format!(
                "\nCOMMENT ON INDEX {qualified_name} IS {};",
                self.string_literal(comment)
            ));
        }
        Ok(sql)
    }

    fn drop_index(
        &self,
        schema: Option<&str>,
        table: &str,
        index: &str,
    ) -> Result<String, PyroError> {
        if index == "PRIMARY" {
            let table_ref = self.qualify_table(schema, table)?;
            let constraint = self.quote_identifier(&format!("{}_pkey", table.trim()))?;
            return Ok(format!(
                "ALTER TABLE {table_ref} DROP CONSTRAINT {constraint};"
            ));
        }
        Ok(format!(
            "DROP INDEX {};",
            self.qualify_table(schema, index)?
        ))
    }

    /// The new name is never qualified: the table stays in its schema.
    fn rename_table(
        &self,
        schema: Option<&str>,
        table: &str,
        new_name: &str,
    ) -> Result<String, PyroError> {
        Ok(format!(
            "ALTER TABLE {} RENAME TO {};",
            self.qualify_table(schema, table)?,
            self.quote_identifier(new_name)?
        ))
    }

    /// Every value is written as a quoted literal, which PostgreSQL types
    /// from its context (`'42'` fits an integer, a numeric or a text column).
    fn value_literal(&self, value: &Value) -> String {
        match value {
            Value::Null => "NULL".into(),
            Value::Bool(flag) => if *flag { "'true'" } else { "'false'" }.into(),
            Value::Number(number) => self.string_literal(&number.to_string()),
            Value::String(text) => self.string_literal(text),
            other => self.string_literal(&other.to_string()),
        }
    }
}

impl Dialect for DuckDbDialect {
    fn quote_name(&self, name: &str) -> String {
        POSTGRES_DIALECT.quote_name(name)
    }

    fn ddl(&self) -> &'static DdlRules {
        &DUCKDB_DDL
    }

    fn identifier_quote(&self) -> char {
        '"'
    }

    /// Foreign keys cannot be switched off: tables load in the order of their
    /// keys. The statement does nothing.
    fn foreign_key_checks(&self, _enabled: bool) -> &'static str {
        "SELECT 1"
    }

    fn quote_identifier(&self, name: &str) -> Result<String, PyroError> {
        POSTGRES_DIALECT.quote_identifier(name)
    }

    fn string_literal(&self, text: &str) -> String {
        POSTGRES_DIALECT.string_literal(text)
    }

    /// Without digits it is the empty value; an odd digit count gets a zero.
    fn hex_literal(&self, hex: &str) -> String {
        let padding = if hex.len().is_multiple_of(2) { "" } else { "0" };
        format!("from_hex('{padding}{hex}')")
    }

    fn begin_transaction(&self) -> &'static str {
        "BEGIN"
    }

    /// Rows are identified by their primary key or by `rowid`.
    fn single_row_limit(&self) -> &'static str {
        ""
    }

    fn row_locator(&self) -> Option<(&'static str, &'static str)> {
        Some(("rowid", " LIMIT 1"))
    }

    fn truncate_table(&self, table_ref: &str) -> String {
        format!("TRUNCATE TABLE {table_ref};")
    }

    fn insert_ignore(&self) -> &'static str {
        "INSERT OR IGNORE INTO"
    }

    fn upsert_suffix(&self, quoted_columns: &[String], quoted_key_columns: &[String]) -> String {
        SQLITE_DIALECT.upsert_suffix(quoted_columns, quoted_key_columns)
    }

    /// The index lives in the schema of its table.
    fn create_index(&self, req: &CreateIndexRequest) -> Result<String, PyroError> {
        let keyword = match req.index_type.to_uppercase().as_str() {
            "UNIQUE" => "UNIQUE INDEX",
            "INDEX" | "ART" | "BTREE" | "" => "INDEX",
            other => {
                return Err(PyroError::InvalidOperation(crate::tr!(
                    "db.duckdb.indexType",
                    other = other
                )))
            }
        };
        let table_ref = self.qualify_table(Some(&req.database), &req.table)?;
        let name = self.quote_identifier(&req.index_name)?;
        let columns = quoted_index_columns(self, &req.columns)?;
        let mut sql = format!("CREATE {keyword} {name} ON {table_ref} ({columns});");
        if let Some(comment) = req.comment.as_deref().filter(|c| !c.is_empty()) {
            let index = self.qualify_table(Some(&req.database), &req.index_name)?;
            sql.push_str(&format!(
                "\nCOMMENT ON INDEX {index} IS {};",
                self.string_literal(comment)
            ));
        }
        Ok(sql)
    }

    fn drop_index(
        &self,
        schema: Option<&str>,
        _table: &str,
        index: &str,
    ) -> Result<String, PyroError> {
        if index == "PRIMARY" {
            // `duckdb::design::drop_index` drops keys creating the table again.
            return Err(PyroError::InvalidOperation(crate::tr!(
                "db.duckdb.indexNotFound",
                name = index
            )));
        }
        Ok(format!(
            "DROP INDEX {};",
            self.qualify_table(schema, index)?
        ))
    }

    fn rename_table(
        &self,
        schema: Option<&str>,
        table: &str,
        new_name: &str,
    ) -> Result<String, PyroError> {
        POSTGRES_DIALECT.rename_table(schema, table, new_name)
    }

    /// DuckDB converts a quoted literal to whatever the column is.
    fn value_literal(&self, value: &Value) -> String {
        POSTGRES_DIALECT.value_literal(value)
    }
}

impl Dialect for OracleDialect {
    fn quote_name(&self, name: &str) -> String {
        format!("\"{}\"", name.replace('"', "\"\""))
    }

    /// SQL:2008 row limiting, available since Oracle 12c.
    fn page_clause(&self, limit: u64, offset: u64) -> String {
        if offset == 0 {
            format!(" FETCH FIRST {limit} ROWS ONLY")
        } else {
            format!(" OFFSET {offset} ROWS FETCH NEXT {limit} ROWS ONLY")
        }
    }

    fn row_value_comparison(&self) -> bool {
        false
    }

    fn keyed_merge_source(&self) -> Option<&'static str> {
        Some("dual")
    }

    /// `CLOB`/`NCLOB` of any length.
    fn text_equals(&self, quoted_column: &str, value: &str) -> String {
        format!("DBMS_LOB.COMPARE({quoted_column}, TO_CLOB({value})) = 0")
    }

    fn row_locator(&self) -> Option<(&'static str, &'static str)> {
        Some(("ROWID", " AND ROWNUM = 1"))
    }

    fn ddl(&self) -> &'static DdlRules {
        &ORACLE_DDL
    }

    fn identifier_quote(&self) -> char {
        '"'
    }

    /// Oracle has no session switch for foreign keys: constraints are
    /// disabled one by one. The statement does nothing.
    fn foreign_key_checks(&self, _enabled: bool) -> &'static str {
        "BEGIN NULL; END;"
    }

    fn quote_identifier(&self, name: &str) -> Result<String, PyroError> {
        validate_identifier(name)?;
        Ok(format!("\"{}\"", name.trim().replace('"', "\"\"")))
    }

    /// Backslashes are literal; only quotes are doubled. Note that Oracle
    /// stores `''` as NULL.
    fn string_literal(&self, text: &str) -> String {
        format!("'{}'", text.replace('\0', "").replace('\'', "''"))
    }

    fn hex_literal(&self, hex: &str) -> String {
        if hex.is_empty() {
            "NULL".to_string()
        } else {
            format!("HEXTORAW('{hex}')")
        }
    }

    /// The column itself: the backend reads binary columns aliased
    /// `__pyro_hex_N` as hexadecimal, so a BLOB of any length keeps its
    /// bytes (`RAWTOHEX` stops at 2000 bytes).
    fn hex_expression(&self, quoted_column: &str) -> String {
        quoted_column.to_string()
    }

    /// Identity columns restart after the highest value. A column that is no
    /// identity (ORA-30673) is left alone.
    fn sync_sequence(&self, table_ref: &str, column: &str) -> Option<String> {
        let sql = format!(
            "ALTER TABLE {table_ref} MODIFY ({} GENERATED BY DEFAULT AS IDENTITY (START WITH LIMIT VALUE))",
            self.quote_name(column)
        );
        Some(format!(
            "BEGIN EXECUTE IMMEDIATE {}; EXCEPTION WHEN OTHERS THEN IF SQLCODE != -30673 THEN RAISE; END IF; END;",
            self.string_literal(&sql)
        ))
    }

    /// Transactions start on their own; the savepoint only marks the start.
    fn begin_transaction(&self) -> &'static str {
        "SAVEPOINT pyro_begin"
    }

    /// Rows are identified by their key, or by `ROWID`.
    fn single_row_limit(&self) -> &'static str {
        ""
    }

    fn truncate_table(&self, table_ref: &str) -> String {
        format!("TRUNCATE TABLE {table_ref};")
    }

    /// Oracle has no `INSERT IGNORE` nor `ON CONFLICT`: copies that need
    /// them use `MERGE` (phase 5 of docs/ORACLE_PLAN.md).
    fn insert_ignore(&self) -> &'static str {
        "INSERT INTO"
    }

    fn upsert_suffix(&self, _quoted_columns: &[String], _quoted_key_columns: &[String]) -> String {
        String::new()
    }

    /// Index names live in the schema of their table; Oracle has no index
    /// comments.
    fn create_index(&self, req: &CreateIndexRequest) -> Result<String, PyroError> {
        let keyword = match req.index_type.to_uppercase().as_str() {
            "UNIQUE" => "UNIQUE INDEX",
            "INDEX" | "BTREE" | "NORMAL" | "" => "INDEX",
            "BITMAP" => "BITMAP INDEX",
            other => {
                return Err(PyroError::InvalidOperation(crate::tr!(
                    "db.dialect.__4",
                    other = other
                )))
            }
        };
        let table_ref = self.qualify_table(Some(&req.database), &req.table)?;
        let name = self.qualify_table(Some(&req.database), &req.index_name)?;
        // Function-based indexes: an entry with parentheses is an expression
        // (`UPPER("NAME")`), written as is.
        let mut parts = Vec::with_capacity(req.columns.len());
        for column in &req.columns {
            let column = column.trim();
            if column.contains('(') {
                if !crate::db::schema_design::is_safe_expression(column) {
                    return Err(PyroError::InvalidOperation(crate::tr!(
                        "db.dialect.__5",
                        column = column
                    )));
                }
                parts.push(column.to_string());
            } else {
                parts.push(quoted_index_columns(self, &[column.to_string()])?);
            }
        }
        if parts.is_empty() {
            quoted_index_columns(self, &[])?;
        }
        let columns = parts.join(", ");
        Ok(format!(
            "CREATE {keyword} {name} ON {table_ref} ({columns});"
        ))
    }

    fn drop_index(
        &self,
        schema: Option<&str>,
        table: &str,
        index: &str,
    ) -> Result<String, PyroError> {
        if index == "PRIMARY" {
            return Ok(format!(
                "ALTER TABLE {} DROP PRIMARY KEY;",
                self.qualify_table(schema, table)?
            ));
        }
        Ok(format!(
            "DROP INDEX {};",
            self.qualify_table(schema, index)?
        ))
    }

    /// The new name is never qualified: the table stays in its schema.
    fn rename_table(
        &self,
        schema: Option<&str>,
        table: &str,
        new_name: &str,
    ) -> Result<String, PyroError> {
        Ok(format!(
            "ALTER TABLE {} RENAME TO {};",
            self.qualify_table(schema, table)?,
            self.quote_identifier(new_name)?
        ))
    }
}

impl Dialect for FirebirdDialect {
    fn quote_name(&self, name: &str) -> String {
        format!("\"{}\"", name.replace('"', "\"\""))
    }

    fn ddl(&self) -> &'static DdlRules {
        &FIREBIRD_DDL
    }

    fn identifier_quote(&self) -> char {
        '"'
    }

    /// Firebird has no schemas (D2): a connection is bound to one database.
    fn qualify_table(&self, _schema: Option<&str>, table: &str) -> Result<String, PyroError> {
        self.quote_identifier(table)
    }

    /// Identity columns restart after the highest copied value (Firebird 4+:
    /// `RESTART WITH n` makes `n` the next value). Not an identity: no-op.
    /// It runs after the data commits; Firebird refuses to alter a table the
    /// same transaction wrote to.
    fn sync_sequence(&self, table_ref: &str, column: &str) -> Option<String> {
        let relation = crate::db::firebird::sql::object_name(table_ref)?;
        let column_ref = self.quote_name(column);
        let alter = format!("ALTER TABLE {table_ref} ALTER COLUMN {column_ref} RESTART WITH ");
        Some(format!(
            "EXECUTE BLOCK AS DECLARE next_value BIGINT; BEGIN \
             IF (EXISTS (SELECT 1 FROM RDB$RELATION_FIELDS WHERE RDB$RELATION_NAME = {} \
             AND RDB$FIELD_NAME = {} AND RDB$IDENTITY_TYPE IS NOT NULL)) THEN BEGIN \
             SELECT COALESCE(MAX({column_ref}), 0) + 1 FROM {table_ref} INTO :next_value; \
             EXECUTE STATEMENT {} || next_value; END END",
            self.string_literal(&relation),
            self.string_literal(column),
            self.string_literal(&alter)
        ))
    }

    /// Firebird has no session-level switch for foreign key checks.
    fn foreign_key_checks(&self, _enabled: bool) -> &'static str {
        ""
    }

    fn quote_identifier(&self, name: &str) -> Result<String, PyroError> {
        validate_identifier(name)?;
        Ok(format!("\"{}\"", name.trim().replace('"', "\"\"")))
    }

    /// Backslashes are literal in Firebird; only single quotes are doubled.
    fn string_literal(&self, text: &str) -> String {
        format!("'{}'", text.replace('\0', "").replace('\'', "''"))
    }

    fn hex_literal(&self, hex: &str) -> String {
        if hex.is_empty() {
            "x''".to_string()
        } else {
            format!("x'{hex}'")
        }
    }

    /// Return the raw value: Firebird 4.0.0–4.0.5 do not provide HEX_ENCODE.
    /// The Firebird row adapter converts binary values to hex in Rust when
    /// the SELECT alias uses the internal __pyro_hex_ / __pyro_pk_hex_ prefix.
    fn hex_expression(&self, quoted_column: &str) -> String {
        quoted_column.to_string()
    }

    /// SQL:2008 row limiting, supported in Firebird 3+.
    fn page_clause(&self, limit: u64, offset: u64) -> String {
        if offset == 0 {
            format!(" FETCH FIRST {limit} ROWS ONLY")
        } else {
            format!(" OFFSET {offset} ROWS FETCH NEXT {limit} ROWS ONLY")
        }
    }

    fn text_equals(&self, quoted_column: &str, value: &str) -> String {
        format!("{quoted_column} = {value}")
    }

    fn row_value_comparison(&self) -> bool {
        false
    }

    fn row_locator(&self) -> Option<(&'static str, &'static str)> {
        Some(("RDB$DB_KEY", " FETCH FIRST 1 ROWS ONLY"))
    }

    fn begin_transaction(&self) -> &'static str {
        "SET TRANSACTION"
    }

    /// Firebird supports `ROWS 1` directly on `UPDATE` and `DELETE`.
    fn single_row_limit(&self) -> &'static str {
        " ROWS 1"
    }

    /// Firebird has no `TRUNCATE TABLE`.
    fn truncate_table(&self, table_ref: &str) -> String {
        format!("DELETE FROM {table_ref};")
    }

    fn insert_ignore(&self) -> &'static str {
        "INSERT INTO"
    }

    fn upsert_suffix(&self, _quoted_columns: &[String], _quoted_key_columns: &[String]) -> String {
        String::new()
    }

    fn keyed_merge_source(&self) -> Option<&'static str> {
        Some("RDB$DATABASE")
    }

    fn create_index(&self, req: &CreateIndexRequest) -> Result<String, PyroError> {
        let upper_type = req.index_type.trim().to_ascii_uppercase();
        let (unique, direction) = match upper_type.as_str() {
            "UNIQUE" => ("UNIQUE ", ""),
            "UNIQUE DESC" | "UNIQUE DESCENDING" => ("UNIQUE ", "DESCENDING "),
            "DESC" | "DESCENDING" => ("", "DESCENDING "),
            "INDEX" | "BTREE" | "ASC" | "ASCENDING" | "NORMAL" | "" => ("", ""),
            other => {
                return Err(PyroError::InvalidOperation(crate::tr!(
                    "db.dialect.__6",
                    other = other
                )))
            }
        };
        let table_ref = self.qualify_table(Some(&req.database), &req.table)?;
        let name = self.quote_identifier(&req.index_name)?;
        if req.columns.is_empty() {
            quoted_index_columns(self, &[])?;
        }
        // Expression index: `CREATE INDEX ix ON t COMPUTED BY (expr)`.
        if req.columns.len() == 1 && req.columns[0].trim().contains('(') {
            let expr = req.columns[0].trim();
            if !crate::db::schema_design::is_safe_expression(expr) {
                return Err(PyroError::InvalidOperation(crate::tr!(
                    "db.dialect.__7",
                    expr = expr
                )));
            }
            return Ok(format!(
                "CREATE {unique}{direction}INDEX {name} ON {table_ref} COMPUTED BY ({expr});"
            ));
        }
        let columns = quoted_index_columns(self, &req.columns)?;
        Ok(format!(
            "CREATE {unique}{direction}INDEX {name} ON {table_ref} ({columns});"
        ))
    }

    fn drop_index(
        &self,
        _schema: Option<&str>,
        table: &str,
        index: &str,
    ) -> Result<String, PyroError> {
        if index == "PRIMARY" {
            return Err(PyroError::InvalidOperation(
                crate::tr!("db.dialect.__8").into(),
            ));
        }
        let _ = table;
        Ok(format!("DROP INDEX {};", self.quote_identifier(index)?))
    }

    fn rename_table(
        &self,
        _schema: Option<&str>,
        _table: &str,
        _new_name: &str,
    ) -> Result<String, PyroError> {
        Err(PyroError::InvalidOperation(
            crate::tr!("db.dialect.__9").into(),
        ))
    }

    fn value_literal(&self, value: &Value) -> String {
        match value {
            Value::Null => "NULL".into(),
            Value::Bool(flag) => if *flag { "TRUE" } else { "FALSE" }.into(),
            Value::Number(number) => number.to_string(),
            Value::String(text) => self.string_literal(text),
            other => self.string_literal(&other.to_string()),
        }
    }
}

impl Dialect for SqlServerDialect {
    fn quote_name(&self, name: &str) -> String {
        format!("[{}]", name.replace(']', "]]"))
    }

    fn ddl(&self) -> &'static DdlRules {
        &SQLSERVER_DDL
    }

    fn identifier_quote(&self) -> char {
        '['
    }

    fn foreign_key_checks(&self, _enabled: bool) -> &'static str {
        ""
    }

    fn sync_sequence(&self, table_ref: &str, _column: &str) -> Option<String> {
        let escaped = self.string_literal(table_ref);
        Some(format!(
            "IF EXISTS (SELECT 1 FROM sys.identity_columns WHERE object_id = OBJECT_ID({escaped})) \
             DBCC CHECKIDENT ({escaped}, RESEED)"
        ))
    }

    fn quote_identifier(&self, name: &str) -> Result<String, PyroError> {
        validate_identifier(name)?;
        Ok(format!("[{}]", name.trim().replace(']', "]]")))
    }

    /// Unicode T-SQL string literal (`N'...'`); backslashes are literal and
    /// single quotes are doubled.
    fn string_literal(&self, text: &str) -> String {
        format!("N'{}'", text.replace('\0', "").replace('\'', "''"))
    }

    fn hex_literal(&self, hex: &str) -> String {
        if hex.is_empty() {
            "0x".to_string()
        } else {
            format!("0x{hex}")
        }
    }

    fn hex_expression(&self, quoted_column: &str) -> String {
        format!("CONVERT(varchar(max), {quoted_column}, 2)")
    }

    fn begin_transaction(&self) -> &'static str {
        "BEGIN TRANSACTION"
    }

    fn page_clause(&self, limit: u64, offset: u64) -> String {
        format!(" OFFSET {offset} ROWS FETCH NEXT {limit} ROWS ONLY")
    }

    fn row_value_comparison(&self) -> bool {
        false
    }

    fn text_equals(&self, quoted_column: &str, value: &str) -> String {
        format!("CAST({quoted_column} AS nvarchar(max)) = {value}")
    }

    fn single_row_limit(&self) -> &'static str {
        ""
    }

    fn truncate_table(&self, table_ref: &str) -> String {
        format!("TRUNCATE TABLE {table_ref}")
    }

    fn insert_ignore(&self) -> &'static str {
        "INSERT INTO"
    }

    fn upsert_suffix(&self, _quoted_columns: &[String], _quoted_key_columns: &[String]) -> String {
        String::new()
    }

    fn keyed_merge_source(&self) -> Option<&'static str> {
        Some("(SELECT 1 AS pyro_one) AS PYRO_SOURCE")
    }

    fn explicit_identity_wrapper(
        &self,
        table_ref: &str,
        column_names: &[String],
    ) -> Option<(String, String)> {
        Some(crate::db::sqlserver::sql::identity_insert_wrapper(
            table_ref,
            column_names,
        ))
    }

    fn create_index(&self, req: &CreateIndexRequest) -> Result<String, PyroError> {
        let table_ref = self.qualify_table(Some(&req.database), &req.table)?;
        let index_name = self.quote_identifier(&req.index_name)?;
        let columns = quoted_index_columns(self, &req.columns)?;
        let keyword = match req.index_type.to_ascii_uppercase().as_str() {
            "UNIQUE" => "UNIQUE NONCLUSTERED INDEX",
            "CLUSTERED" => "CLUSTERED INDEX",
            "UNIQUE CLUSTERED" => "UNIQUE CLUSTERED INDEX",
            "NONCLUSTERED" | "INDEX" | "" => "NONCLUSTERED INDEX",
            other => {
                return Err(PyroError::InvalidOperation(crate::tr!(
                    "db.dialect.__10",
                    other = other
                )));
            }
        };
        Ok(format!(
            "CREATE {keyword} {index_name} ON {table_ref} ({columns});"
        ))
    }

    fn drop_index(
        &self,
        schema: Option<&str>,
        table: &str,
        index: &str,
    ) -> Result<String, PyroError> {
        let table_ref = self.qualify_table(schema, table)?;
        let index_name = self.quote_identifier(index)?;
        Ok(format!("DROP INDEX {index_name} ON {table_ref};"))
    }

    fn rename_table(
        &self,
        schema: Option<&str>,
        table: &str,
        new_name: &str,
    ) -> Result<String, PyroError> {
        // sp_rename parses the old name, so each part is bracket-quoted
        // (names with dots or brackets); the new name is taken literally.
        let qualified = match non_blank(schema) {
            Some(s) => format!("{}.{}", self.quote_name(s), self.quote_name(table)),
            None => self.quote_name(table),
        };
        Ok(format!(
            "EXEC sp_rename {}, {};",
            self.string_literal(&qualified),
            self.string_literal(new_name)
        ))
    }
}

fn quoted_index_columns(dialect: &dyn Dialect, columns: &[String]) -> Result<String, PyroError> {
    if columns.is_empty() {
        return Err(PyroError::InvalidOperation(
            crate::tr!("db.dialect.__11").into(),
        ));
    }
    let quoted = columns
        .iter()
        .map(|column| dialect.quote_identifier(column))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(quoted.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn firebird_binary_hex_expression_keeps_raw_column_for_rust_encoding() {
        assert_eq!(FIREBIRD_DIALECT.hex_expression("\"BIN\""), "\"BIN\"");
        assert_eq!(FIREBIRD_DIALECT.hex_literal("00FF"), "x'00FF'");
    }

    #[test]
    fn oracle_literals_and_indexes() {
        assert_eq!(ORACLE_DIALECT.string_literal("O'R\\x"), "'O''R\\x'");
        assert_eq!(ORACLE_DIALECT.hex_literal("CAFE"), "HEXTORAW('CAFE')");
        assert_eq!(
            ORACLE_DIALECT.qualify_table(Some("HR"), "EMP").unwrap(),
            "\"HR\".\"EMP\""
        );
        let req = CreateIndexRequest {
            database: "HR".into(),
            table: "EMP".into(),
            index_name: "EMP_IX".into(),
            index_type: "BITMAP".into(),
            columns: vec!["DEPT".into()],
            comment: Some("ignored".into()),
        };
        assert_eq!(
            ORACLE_DIALECT.create_index(&req).unwrap(),
            "CREATE BITMAP INDEX \"HR\".\"EMP_IX\" ON \"HR\".\"EMP\" (\"DEPT\");"
        );
        assert_eq!(
            ORACLE_DIALECT
                .drop_index(Some("HR"), "EMP", "PRIMARY")
                .unwrap(),
            "ALTER TABLE \"HR\".\"EMP\" DROP PRIMARY KEY;"
        );
        let function_index = CreateIndexRequest {
            index_type: "INDEX".into(),
            columns: vec!["UPPER(\"NAME\")".into(), "DEPT".into()],
            ..req
        };
        assert_eq!(
            ORACLE_DIALECT.create_index(&function_index).unwrap(),
            "CREATE INDEX \"HR\".\"EMP_IX\" ON \"HR\".\"EMP\" (UPPER(\"NAME\"), \"DEPT\");"
        );
        let injected = CreateIndexRequest {
            columns: vec!["UPPER(NAME)); DROP TABLE x; --".into()],
            ..function_index
        };
        assert!(ORACLE_DIALECT.create_index(&injected).is_err());
    }

    fn index_request(index_type: &str) -> CreateIndexRequest {
        CreateIndexRequest {
            database: "main".into(),
            table: "orders".into(),
            index_name: "idx_customer".into(),
            index_type: index_type.into(),
            columns: vec!["customer_id".into(), "created_at".into()],
            comment: None,
        }
    }

    #[test]
    fn sqlite_quotes_with_double_quotes() {
        assert_eq!(
            SQLITE_DIALECT.quote_identifier("a\"b").unwrap(),
            "\"a\"\"b\""
        );
        assert_eq!(
            SQLITE_DIALECT.qualify_table(Some("main"), "t").unwrap(),
            "\"main\".\"t\""
        );
        assert_eq!(MYSQL_DIALECT.qualify_table(None, "t").unwrap(), "`t`");
    }

    #[test]
    fn sqlite_literals_do_not_escape_backslashes() {
        assert_eq!(
            SQLITE_DIALECT.value_literal(&json!("C:\\x'y")),
            "'C:\\x''y'"
        );
        assert_eq!(MYSQL_DIALECT.value_literal(&json!("C:\\x")), "'C:\\\\x'");
        assert_eq!(
            MYSQL_DIALECT.value_literal(&json!("O'R")),
            crate::db::query::json_value_to_sql_literal(&json!("O'R"))
        );
    }

    #[test]
    fn sqlite_index_ddl_prefixes_the_index_name_with_the_schema() {
        assert_eq!(
            SQLITE_DIALECT.create_index(&index_request("UNIQUE")).unwrap(),
            "CREATE UNIQUE INDEX \"main\".\"idx_customer\" ON \"orders\" (\"customer_id\", \"created_at\");"
        );
        assert!(SQLITE_DIALECT
            .create_index(&index_request("FULLTEXT"))
            .is_err());
        assert_eq!(
            SQLITE_DIALECT
                .drop_index(Some("main"), "orders", "idx_customer")
                .unwrap(),
            "DROP INDEX \"main\".\"idx_customer\";"
        );
    }

    #[test]
    fn mysql_index_ddl_is_unchanged() {
        assert_eq!(
            MYSQL_DIALECT.create_index(&index_request("INDEX")).unwrap(),
            "ALTER TABLE `main`.`orders` ADD INDEX `idx_customer` (`customer_id`, `created_at`);"
        );
        assert_eq!(
            MYSQL_DIALECT.drop_index(None, "orders", "PRIMARY").unwrap(),
            "ALTER TABLE `orders` DROP PRIMARY KEY;"
        );
    }

    #[test]
    fn renames_tables_in_each_engine_syntax() {
        assert_eq!(
            MYSQL_DIALECT.rename_table(Some("app"), "a", "b").unwrap(),
            "RENAME TABLE `app`.`a` TO `app`.`b`;"
        );
        assert_eq!(
            SQLITE_DIALECT.rename_table(Some("main"), "a", "b").unwrap(),
            "ALTER TABLE \"main\".\"a\" RENAME TO \"b\";"
        );
    }

    #[test]
    fn upserts_follow_each_engine_syntax() {
        let columns = vec!["\"id\"".to_string(), "\"name\"".to_string()];
        let keys = vec!["\"id\"".to_string()];
        assert_eq!(
            SQLITE_DIALECT.upsert_suffix(&columns, &keys),
            " ON CONFLICT (\"id\") DO UPDATE SET \"name\" = excluded.\"name\""
        );
        assert_eq!(
            SQLITE_DIALECT.upsert_suffix(&keys, &keys),
            " ON CONFLICT (\"id\") DO NOTHING"
        );
        assert_eq!(
            MYSQL_DIALECT.upsert_suffix(&["`id`".into(), "`name`".into()], &["`id`".into()]),
            " ON DUPLICATE KEY UPDATE `id` = VALUES(`id`), `name` = VALUES(`name`)"
        );
    }

    #[test]
    fn ddl_rules_describe_each_engine() {
        let mysql = MYSQL_DIALECT.ddl();
        let sqlite = SQLITE_DIALECT.ddl();
        assert_eq!(mysql.create_table_options, " ENGINE=InnoDB");
        assert_eq!(sqlite.create_table_options, "");
        assert_eq!(mysql.alter_strategy, AlterStrategy::InPlace);
        assert_eq!(sqlite.alter_strategy, AlterStrategy::RebuildTable);
        assert!(sqlite.auto_increment_is_primary_key && !mysql.auto_increment_is_primary_key);
        assert_eq!(MYSQL_DIALECT.quote_name("a`b"), "`a``b`");
        assert_eq!(SQLITE_DIALECT.quote_name("a\"b"), "\"a\"\"b\"");
    }

    #[test]
    fn foreign_key_checks_follow_each_engine_syntax() {
        assert_eq!(
            MYSQL_DIALECT.foreign_key_checks(false),
            "SET FOREIGN_KEY_CHECKS = 0"
        );
        assert_eq!(
            SQLITE_DIALECT.foreign_key_checks(true),
            "PRAGMA foreign_keys = ON"
        );
        assert!(MYSQL_DIALECT
            .bulk_load_checks(false)
            .contains("UNIQUE_CHECKS = 0"));
        assert_eq!(
            SQLITE_DIALECT.bulk_load_checks(false),
            "PRAGMA foreign_keys = OFF;"
        );
    }

    #[test]
    fn postgres_literals_and_identifiers() {
        assert_eq!(
            POSTGRES_DIALECT.quote_identifier("a\"b").unwrap(),
            "\"a\"\"b\""
        );
        assert_eq!(
            POSTGRES_DIALECT.qualify_table(Some("public"), "t").unwrap(),
            "\"public\".\"t\""
        );
        assert_eq!(POSTGRES_DIALECT.string_literal("C:\\x'y"), "'C:\\x''y'");
        assert_eq!(POSTGRES_DIALECT.value_literal(&json!(42)), "'42'");
        assert_eq!(POSTGRES_DIALECT.value_literal(&json!(true)), "'true'");
        assert_eq!(POSTGRES_DIALECT.value_literal(&json!(null)), "NULL");
        assert_eq!(POSTGRES_DIALECT.hex_literal("abc"), "'\\x0abc'::bytea");
    }

    #[test]
    fn postgres_index_and_rename_ddl() {
        let mut req = index_request("GIN");
        req.database = "public".into();
        assert_eq!(
            POSTGRES_DIALECT.create_index(&req).unwrap(),
            "CREATE INDEX \"idx_customer\" ON \"public\".\"orders\" USING gin (\"customer_id\", \"created_at\");"
        );
        assert_eq!(
            POSTGRES_DIALECT
                .drop_index(Some("public"), "t", "idx")
                .unwrap(),
            "DROP INDEX \"public\".\"idx\";"
        );
        assert_eq!(
            POSTGRES_DIALECT.rename_table(Some("s"), "a", "b").unwrap(),
            "ALTER TABLE \"s\".\"a\" RENAME TO \"b\";"
        );
        assert_eq!(
            POSTGRES_DIALECT.upsert_suffix(&["\"a\"".into(), "\"b\"".into()], &["\"a\"".into()]),
            " ON CONFLICT (\"a\") DO UPDATE SET \"b\" = excluded.\"b\""
        );
    }

    #[test]
    fn hex_literals_pad_odd_length_in_sqlite() {
        assert_eq!(MYSQL_DIALECT.hex_literal("A"), "0xA");
        assert_eq!(SQLITE_DIALECT.hex_literal("A"), "X'0A'");
        assert_eq!(SQLITE_DIALECT.hex_literal("ABCD"), "X'ABCD'");
        assert_eq!(SQLITE_DIALECT.hex_literal(""), "X''");
    }
}
