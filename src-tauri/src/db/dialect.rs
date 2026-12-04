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

    /// Statement that opens an explicit transaction.
    fn begin_transaction(&self) -> &'static str;

    /// Clause appended to single-row `UPDATE`/`DELETE` statements.
    fn single_row_limit(&self) -> &'static str;

    fn truncate_table(&self, table_ref: &str) -> String;

    fn insert_ignore(&self) -> &'static str;

    /// Upsert suffix that overwrites `columns` with the incoming row.
    fn upsert_suffix(&self, quoted_columns: &[String], quoted_key_columns: &[String]) -> String;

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
};

pub struct MySqlDialect;
pub struct SqliteDialect;

pub static MYSQL_DIALECT: MySqlDialect = MySqlDialect;
pub static SQLITE_DIALECT: SqliteDialect = SqliteDialect;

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
            "''".to_string()
        } else if hex.len() % 2 != 0 {
            format!("X'0{hex}'")
        } else {
            format!("X'{hex}'")
        }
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
                return Err(PyroError::InvalidOperation(format!(
                    "SQLite no admite índices de tipo {other}."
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
                "SQLite no permite eliminar la clave primaria; hay que recrear la tabla.".into(),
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

fn quoted_index_columns(dialect: &dyn Dialect, columns: &[String]) -> Result<String, PyroError> {
    if columns.is_empty() {
        return Err(PyroError::InvalidOperation(
            "Debes especificar al menos una columna para el índice.".into(),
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
    fn hex_literals_pad_odd_length_in_sqlite() {
        assert_eq!(MYSQL_DIALECT.hex_literal("A"), "0xA");
        assert_eq!(SQLITE_DIALECT.hex_literal("A"), "X'0A'");
        assert_eq!(SQLITE_DIALECT.hex_literal("ABCD"), "X'ABCD'");
        assert_eq!(SQLITE_DIALECT.hex_literal(""), "''");
    }
}
