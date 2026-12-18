use super::engine::DbEngine;
use super::models::{
    ColumnMetadata, DiffType, MigrationPlan, MigrationStatement, SchemaDiffResult,
};
use super::safe_mode::DangerLevel;
use super::schema_design::{
    column_sql, data_loss_risks, design_column, is_generated_extra, modify_column_sql, qi, qt,
    tsql_drop_default, TargetSchemaGuard,
};

/// Column definition for CREATE/ALTER TABLE, built with the schema designer's
/// column model: literal and expression defaults, `ON UPDATE`, collation and
/// comment are kept, and the raw `EXTRA` text is never copied into the SQL.
pub fn format_column_definition(col: &ColumnMetadata) -> String {
    column_definition(DbEngine::MySql, col)
}

fn column_definition(engine: DbEngine, col: &ColumnMetadata) -> String {
    let column = design_column(engine, col.clone(), true);
    column_sql(engine, &column, true)
}

/// `CREATE [UNIQUE] INDEX` for engines whose indexes live outside the table.
fn create_index_sql(engine: DbEngine, table: &str, idx: &super::models::IndexMetadata) -> String {
    let columns = idx
        .columns
        .iter()
        .map(|c| qi(engine, &c.column_name))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "CREATE {}INDEX {} ON {} ({columns});",
        if idx.is_unique { "UNIQUE " } else { "" },
        qi(engine, &idx.key_name),
        qt(engine, table)
    )
}

/// `DROP INDEX`: SQL Server names the table, other engines only the index.
fn drop_index_sql(engine: DbEngine, table: &str, index: &str) -> String {
    if engine == DbEngine::SqlServer {
        format!("DROP INDEX {} ON {};", qi(engine, index), qt(engine, table))
    } else {
        format!("DROP INDEX {};", qi(engine, index))
    }
}

/// SQL Server keeps a view as its whole `CREATE VIEW schema.name AS …`
/// module: the header is replaced so the view lands in the target schema.
fn sqlserver_view_sql(name: &str, definition: &str) -> String {
    static HEADER: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(
            r#"(?is)\bCREATE\s+(?:OR\s+ALTER\s+)?VIEW\s+(?:(?:\[[^\]]*(?:\]\][^\]]*)*\]|"[^"]*"|[\w@#$]+)\s*\.\s*)*(?:\[[^\]]*(?:\]\][^\]]*)*\]|"[^"]*"|[\w@#$]+)"#,
        )
        .expect("valid view header regex")
    });
    let header = format!("CREATE OR ALTER VIEW {}", qt(DbEngine::SqlServer, name));
    match HEADER.find(definition) {
        Some(found) => format!(
            "{}{header}{}",
            &definition[..found.start()],
            &definition[found.end()..]
        ),
        None => format!("{header} AS {definition}"),
    }
}

/// A SQL Server view module with its header and schema references made
/// neutral, so the same view in two schemas compares equal.
pub(crate) fn comparable_sqlserver_view(name: &str, schema: &str, definition: &str) -> String {
    const NEUTRAL: &str = "pyro$schema";
    let _schema = TargetSchemaGuard::set(DbEngine::SqlServer, NEUTRAL);
    let rewritten = rewrite_schema_prefix(DbEngine::SqlServer, definition, schema, NEUTRAL);
    let view = sqlserver_view_sql(name, rewritten.trim().trim_end_matches(';'));
    // The module keeps the comments that preceded it in its batch.
    let header = format!("CREATE OR ALTER VIEW {}", qt(DbEngine::SqlServer, name));
    view[view.find(&header).unwrap_or(0)..]
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Replaces references to `source` schema (`[src].` or `src.`) with `target`.
fn rewrite_schema_prefix(engine: DbEngine, sql: &str, source: &str, target: &str) -> String {
    let target_prefix = format!("{}.", qi(engine, target));
    let quoted = sql.replace(&format!("{}.", qi(engine, source)), &target_prefix);
    if engine != DbEngine::SqlServer {
        return quoted;
    }
    match regex::Regex::new(&format!(
        r"(?i)(^|[^\w@#$.\]\[]){}\s*\.",
        regex::escape(source)
    )) {
        Ok(bare) => bare
            .replace_all(&quoted, |caps: &regex::Captures| {
                format!("{}{target_prefix}", &caps[1])
            })
            .into_owned(),
        Err(_) => quoted,
    }
}

/// Referenced table of a foreign key, qualified when it is in another schema.
fn referenced_table_sql(engine: DbEngine, fk: &super::models::ForeignKeyMetadata) -> String {
    match &fk.referenced_schema {
        Some(schema) => format!(
            "{}.{}",
            qi(engine, schema),
            qi(engine, &fk.referenced_table)
        ),
        None => qt(engine, &fk.referenced_table),
    }
}

/// Generated columns cannot be recreated from metadata (the expression is not read).
fn is_generated(col: &ColumnMetadata) -> bool {
    is_generated_extra(&col.extra)
}

fn fk_actions_sql(engine: DbEngine, delete_rule: &str, update_rule: &str) -> String {
    if engine == DbEngine::Oracle {
        return match delete_rule.trim().to_ascii_uppercase().as_str() {
            "CASCADE" => " ON DELETE CASCADE".to_string(),
            "SET NULL" => " ON DELETE SET NULL".to_string(),
            _ => String::new(),
        };
    }
    if matches!(engine, DbEngine::Firebird | DbEngine::SqlServer) {
        // Firebird and SQL Server do not accept RESTRICT; use NO ACTION instead.
        let action = |rule: &str| match rule.trim().to_ascii_uppercase().as_str() {
            "RESTRICT" | "" => "NO ACTION".to_string(),
            other => other.to_string(),
        };
        return format!(
            " ON DELETE {} ON UPDATE {}",
            action(delete_rule),
            action(update_rule)
        );
    }
    format!(" ON DELETE {delete_rule} ON UPDATE {update_rule}")
}

/// `ALTER TABLE … ADD PRIMARY KEY` for a key that exists only in the source.
fn add_primary_key(
    engine: DbEngine,
    table: &str,
    idx: &super::models::IndexMetadata,
) -> MigrationStatement {
    let columns = idx
        .columns
        .iter()
        .map(|c| qi(engine, &c.column_name))
        .collect::<Vec<_>>()
        .join(", ");
    MigrationStatement {
        sql: format!(
            "ALTER TABLE {} ADD PRIMARY KEY ({columns});",
            qt(engine, table)
        ),
        description: crate::tr!("db.migration._b1", table = table),
        is_destructive: false,
        danger_level: DangerLevel::Safe,
        target_object: table.to_string(),
    }
}

pub fn generate_migration_plan(diff: &SchemaDiffResult) -> MigrationPlan {
    let engine = diff.engine;
    // SQL Server has no session schema: tables are qualified with the target.
    let _schema = TargetSchemaGuard::set(engine, &diff.target_schema);
    let is_mysql = engine == DbEngine::MySql;
    let is_sqlserver = engine == DbEngine::SqlServer;
    let quote_ident_mysql = |name: &str| qi(engine, name);
    let table_ref = |name: &str| qt(engine, name);
    let add_column = engine.dialect().ddl().add_column;
    let drop_foreign_key = engine.dialect().ddl().drop_foreign_key;
    let mut statements = Vec::new();
    let mut warnings = Vec::new();

    // 1. Process Tables
    for tbl in &diff.tables {
        match tbl.diff_type {
            DiffType::Added => {
                let mut lines = Vec::new();
                let mut pk_cols = Vec::new();

                for col_diff in &tbl.columns {
                    if let Some(ref col) = col_diff.source_column {
                        if is_generated(col) {
                            warnings.push(crate::tr!(
                                "db.migration.__1",
                                table_name = tbl.table_name,
                                name = col.name
                            ));
                            continue;
                        }
                        lines.push(format!("  {}", column_definition(engine, col)));
                        if col.column_key.eq_ignore_ascii_case("pri") {
                            pk_cols.push(quote_ident_mysql(&col.name));
                        }
                    }
                }

                if !pk_cols.is_empty() {
                    lines.push(format!("  PRIMARY KEY ({})", pk_cols.join(", ")));
                }

                let mut separate_indexes = Vec::new();
                for idx_diff in &tbl.indexes {
                    if let Some(ref idx) = idx_diff.source_index {
                        if !idx.is_primary && !is_mysql {
                            separate_indexes.push(create_index_sql(engine, &tbl.table_name, idx));
                        } else if !idx.is_primary {
                            let idx_type = if idx.is_unique { "UNIQUE KEY" } else { "KEY" };
                            let cols_str = idx
                                .columns
                                .iter()
                                .map(|c| quote_ident_mysql(&c.column_name))
                                .collect::<Vec<_>>()
                                .join(", ");
                            lines.push(format!(
                                "  {} {} ({})",
                                idx_type,
                                quote_ident_mysql(&idx.key_name),
                                cols_str
                            ));
                        }
                    }
                }

                let options = if is_mysql {
                    let engine_str = tbl.source_engine.as_deref().unwrap_or("InnoDB");
                    let coll_str = tbl
                        .source_collation
                        .as_deref()
                        .map(|c| format!(" COLLATE={c}"))
                        .unwrap_or_default();
                    format!(" ENGINE={engine_str}{coll_str}")
                } else {
                    engine.dialect().ddl().create_table_options.to_string()
                };

                let create_prefix = if matches!(engine, DbEngine::Firebird | DbEngine::SqlServer) {
                    "CREATE TABLE"
                } else {
                    "CREATE TABLE IF NOT EXISTS"
                };
                let mut sql = format!(
                    "{create_prefix} {} (\n{}\n){};",
                    table_ref(&tbl.table_name),
                    lines.join(",\n"),
                    options
                );
                for index_sql in separate_indexes {
                    sql.push('\n');
                    sql.push_str(&index_sql);
                }

                statements.push(MigrationStatement {
                    sql,
                    description: crate::tr!("db.migration._b2", table_name = tbl.table_name),
                    is_destructive: false,
                    danger_level: DangerLevel::Safe,
                    target_object: tbl.table_name.clone(),
                });
            }
            DiffType::Removed => {
                warnings.push(crate::tr!("db.migration.__2", table_name = tbl.table_name));
                statements.push(MigrationStatement {
                    sql: match engine {
                        DbEngine::Oracle => format!(
                            "DROP TABLE {} CASCADE CONSTRAINTS;",
                            table_ref(&tbl.table_name)
                        ),
                        DbEngine::Firebird => {
                            format!("DROP TABLE {};", table_ref(&tbl.table_name))
                        }
                        _ => format!("DROP TABLE IF EXISTS {};", table_ref(&tbl.table_name)),
                    },
                    description: crate::tr!("db.migration.__3", table_name = tbl.table_name),
                    is_destructive: true,
                    danger_level: DangerLevel::Critical,
                    target_object: tbl.table_name.clone(),
                });
            }
            DiffType::Modified => {
                // Column modifications
                for col_diff in &tbl.columns {
                    match col_diff.diff_type {
                        DiffType::Added => {
                            if let Some(ref col) = col_diff.source_column {
                                if is_generated(col) {
                                    warnings.push(crate::tr!(
                                        "db.migration.__4",
                                        table_name = tbl.table_name,
                                        name = col.name
                                    ));
                                    continue;
                                }
                                let col_def = column_definition(engine, col);
                                statements.push(MigrationStatement {
                                    sql: format!(
                                        "ALTER TABLE {} {add_column} {};",
                                        table_ref(&tbl.table_name),
                                        col_def
                                    ),
                                    description: crate::tr!(
                                        "db.migration._b3",
                                        name = col.name,
                                        table_name = tbl.table_name
                                    ),
                                    is_destructive: false,
                                    danger_level: DangerLevel::Safe,
                                    target_object: tbl.table_name.clone(),
                                });
                            }
                        }
                        DiffType::Removed => {
                            warnings.push(crate::tr!(
                                "db.migration.__5",
                                name = col_diff.name,
                                table_name = tbl.table_name
                            ));
                            let has_default = col_diff
                                .target_column
                                .as_ref()
                                .is_some_and(|c| c.column_default.is_some());
                            if is_sqlserver && has_default {
                                statements.push(MigrationStatement {
                                    sql: tsql_drop_default(&tbl.table_name, &col_diff.name),
                                    description: crate::tr!(
                                        "db.migration._b4",
                                        name = col_diff.name,
                                        table_name = tbl.table_name
                                    ),
                                    is_destructive: false,
                                    danger_level: DangerLevel::Medium,
                                    target_object: tbl.table_name.clone(),
                                });
                            }
                            statements.push(MigrationStatement {
                                sql: if engine == DbEngine::Firebird {
                                    format!(
                                        "ALTER TABLE {} DROP {};",
                                        table_ref(&tbl.table_name),
                                        quote_ident_mysql(&col_diff.name)
                                    )
                                } else {
                                    format!(
                                        "ALTER TABLE {} DROP COLUMN {};",
                                        table_ref(&tbl.table_name),
                                        quote_ident_mysql(&col_diff.name)
                                    )
                                },
                                description: crate::tr!(
                                    "db.migration.__6",
                                    name = col_diff.name,
                                    table_name = tbl.table_name
                                ),
                                is_destructive: true,
                                danger_level: DangerLevel::Critical,
                                target_object: tbl.table_name.clone(),
                            });
                        }
                        DiffType::Modified => {
                            if let Some(ref col) = col_diff.source_column {
                                let target_generated =
                                    col_diff.target_column.as_ref().is_some_and(is_generated);
                                if is_generated(col) || target_generated {
                                    warnings.push(crate::tr!(
                                        "db.migration.__7",
                                        table_name = tbl.table_name,
                                        name = col.name
                                    ));
                                    continue;
                                }
                                let risks = col_diff
                                    .target_column
                                    .as_ref()
                                    .map(|current| {
                                        data_loss_risks(
                                            &design_column(engine, current.clone(), true),
                                            &design_column(engine, col.clone(), true),
                                        )
                                    })
                                    .unwrap_or_default();
                                let risky = !risks.is_empty();
                                for risk in risks {
                                    warnings.push(format!("{}: {}", tbl.table_name, risk));
                                }
                                let identity_changed =
                                    col_diff.target_column.as_ref().is_some_and(|current| {
                                        design_column(engine, current.clone(), true).auto_increment
                                            != design_column(engine, col.clone(), true)
                                                .auto_increment
                                    });
                                if identity_changed
                                    && matches!(
                                        engine,
                                        DbEngine::Oracle | DbEngine::Firebird | DbEngine::SqlServer
                                    )
                                {
                                    warnings.push(crate::tr!(
                                        "db.migration.__8",
                                        table_name = tbl.table_name,
                                        name = col.name,
                                        v2 = engine.display_name()
                                    ));
                                }
                                let sql = match &col_diff.target_column {
                                    Some(current) if !is_mysql => modify_column_sql(
                                        engine,
                                        &tbl.table_name,
                                        &design_column(engine, current.clone(), true),
                                        &design_column(engine, col.clone(), true),
                                    )
                                    .join("\n"),
                                    _ => format!(
                                        "ALTER TABLE {} MODIFY COLUMN {};",
                                        table_ref(&tbl.table_name),
                                        column_definition(engine, col)
                                    ),
                                };
                                if sql.is_empty() {
                                    continue;
                                }
                                statements.push(MigrationStatement {
                                    sql,
                                    description: crate::tr!(
                                        "db.migration.__9",
                                        name = col.name,
                                        table_name = tbl.table_name
                                    ),
                                    is_destructive: risky,
                                    danger_level: if risky {
                                        DangerLevel::Critical
                                    } else {
                                        DangerLevel::Medium
                                    },
                                    target_object: tbl.table_name.clone(),
                                });
                            }
                        }
                        DiffType::Identical => {}
                    }
                }

                // Index modifications
                for idx_diff in &tbl.indexes {
                    match idx_diff.diff_type {
                        DiffType::Added => {
                            if let Some(ref idx) = idx_diff.source_index {
                                if idx.is_primary {
                                    statements.push(add_primary_key(engine, &tbl.table_name, idx));
                                } else {
                                    let idx_type = if idx.is_unique { "UNIQUE" } else { "INDEX" };
                                    let cols_str = idx
                                        .columns
                                        .iter()
                                        .map(|c| quote_ident_mysql(&c.column_name))
                                        .collect::<Vec<_>>()
                                        .join(", ");
                                    statements.push(MigrationStatement {
                                        sql: if is_mysql {
                                            format!(
                                                "ALTER TABLE {} ADD {} {} ({});",
                                                table_ref(&tbl.table_name),
                                                idx_type,
                                                quote_ident_mysql(&idx.key_name),
                                                cols_str
                                            )
                                        } else {
                                            create_index_sql(engine, &tbl.table_name, idx)
                                        },
                                        description: crate::tr!(
                                            "db.migration.__10",
                                            key_name = idx.key_name,
                                            table_name = tbl.table_name
                                        ),
                                        is_destructive: false,
                                        danger_level: DangerLevel::Safe,
                                        target_object: tbl.table_name.clone(),
                                    });
                                }
                            }
                        }
                        DiffType::Removed => {
                            let is_primary = idx_diff.name.eq_ignore_ascii_case("PRIMARY")
                                || idx_diff.target_index.as_ref().is_some_and(|i| i.is_primary);
                            // Primary keys are matched by role: the target's own name is dropped.
                            let index_name = idx_diff
                                .target_index
                                .as_ref()
                                .map(|i| i.key_name.as_str())
                                .unwrap_or(&idx_diff.name);
                            let drop_sql = if !is_mysql {
                                if is_primary {
                                    format!(
                                        "ALTER TABLE {} DROP CONSTRAINT {};",
                                        table_ref(&tbl.table_name),
                                        quote_ident_mysql(index_name)
                                    )
                                } else {
                                    drop_index_sql(engine, &tbl.table_name, index_name)
                                }
                            } else if is_primary {
                                format!(
                                    "ALTER TABLE {} DROP PRIMARY KEY;",
                                    table_ref(&tbl.table_name)
                                )
                            } else {
                                format!(
                                    "ALTER TABLE {} DROP INDEX {};",
                                    table_ref(&tbl.table_name),
                                    quote_ident_mysql(&idx_diff.name)
                                )
                            };
                            statements.push(MigrationStatement {
                                sql: drop_sql,
                                description: crate::tr!(
                                    "db.migration.__11",
                                    name = idx_diff.name,
                                    table_name = tbl.table_name
                                ),
                                is_destructive: false,
                                danger_level: DangerLevel::Medium,
                                target_object: tbl.table_name.clone(),
                            });
                        }
                        DiffType::Modified => {
                            if let Some(ref idx) = idx_diff.source_index {
                                if idx.is_primary {
                                    let drop = match &idx_diff.target_index {
                                        Some(current) if !is_mysql => format!(
                                            "ALTER TABLE {} DROP CONSTRAINT {};",
                                            table_ref(&tbl.table_name),
                                            quote_ident_mysql(&current.key_name)
                                        ),
                                        _ => format!(
                                            "ALTER TABLE {} DROP PRIMARY KEY;",
                                            table_ref(&tbl.table_name)
                                        ),
                                    };
                                    let mut add = add_primary_key(engine, &tbl.table_name, idx);
                                    add.sql = format!("{drop}\n{}", add.sql);
                                    add.danger_level = DangerLevel::Medium;
                                    statements.push(add);
                                } else {
                                    let idx_type = if idx.is_unique { "UNIQUE" } else { "INDEX" };
                                    let cols_str = idx
                                        .columns
                                        .iter()
                                        .map(|c| quote_ident_mysql(&c.column_name))
                                        .collect::<Vec<_>>()
                                        .join(", ");
                                    statements.push(MigrationStatement {
                                        sql: if is_mysql {
                                            format!(
                                                "ALTER TABLE {} DROP INDEX {}, ADD {} {} ({});",
                                                table_ref(&tbl.table_name),
                                                quote_ident_mysql(&idx.key_name),
                                                idx_type,
                                                quote_ident_mysql(&idx.key_name),
                                                cols_str
                                            )
                                        } else {
                                            format!(
                                                "{}\n{}",
                                                drop_index_sql(
                                                    engine,
                                                    &tbl.table_name,
                                                    &idx.key_name
                                                ),
                                                create_index_sql(engine, &tbl.table_name, idx)
                                            )
                                        },
                                        description: crate::tr!(
                                            "db.migration.__12",
                                            key_name = idx.key_name,
                                            table_name = tbl.table_name
                                        ),
                                        is_destructive: false,
                                        danger_level: DangerLevel::Medium,
                                        target_object: tbl.table_name.clone(),
                                    });
                                }
                            }
                        }
                        DiffType::Identical => {}
                    }
                }

                // Foreign Key modifications
                for fk_diff in &tbl.foreign_keys {
                    match fk_diff.diff_type {
                        DiffType::Added => {
                            if let Some(ref fk) = fk_diff.source_fk {
                                statements.push(MigrationStatement {
                                    sql: format!(
                                        "ALTER TABLE {} ADD CONSTRAINT {} FOREIGN KEY ({}) REFERENCES {} ({}){};",
                                        table_ref(&tbl.table_name),
                                        quote_ident_mysql(&fk.name),
                                        quote_ident_mysql(&fk.column_name),
                                        referenced_table_sql(engine, fk),
                                        quote_ident_mysql(&fk.referenced_column),
                                        fk_actions_sql(engine, &fk.delete_rule, &fk.update_rule),
                                    ),
                                    description: crate::tr!("db.migration._b5", name = fk.name, table_name = tbl.table_name),
                                    is_destructive: false,
                                    danger_level: DangerLevel::Safe,
                                    target_object: tbl.table_name.clone(),
                                });
                            }
                        }
                        DiffType::Modified => {
                            if let Some(ref fk) = fk_diff.source_fk {
                                statements.push(MigrationStatement {
                                    sql: format!(
                                        "ALTER TABLE {} {} {};",
                                        table_ref(&tbl.table_name),
                                        drop_foreign_key,
                                        quote_ident_mysql(&fk.name),
                                    ),
                                    description: crate::tr!(
                                        "db.migration._b6",
                                        name = fk.name,
                                        table_name = tbl.table_name
                                    ),
                                    is_destructive: false,
                                    danger_level: DangerLevel::Medium,
                                    target_object: tbl.table_name.clone(),
                                });
                                statements.push(MigrationStatement {
                                    sql: format!(
                                        "ALTER TABLE {} ADD CONSTRAINT {} FOREIGN KEY ({}) REFERENCES {} ({}){};",
                                        table_ref(&tbl.table_name),
                                        quote_ident_mysql(&fk.name),
                                        quote_ident_mysql(&fk.column_name),
                                        referenced_table_sql(engine, fk),
                                        quote_ident_mysql(&fk.referenced_column),
                                        fk_actions_sql(engine, &fk.delete_rule, &fk.update_rule),
                                    ),
                                    description: crate::tr!("db.migration._b7", name = fk.name, table_name = tbl.table_name),
                                    is_destructive: false,
                                    danger_level: DangerLevel::Safe,
                                    target_object: tbl.table_name.clone(),
                                });
                            }
                        }
                        DiffType::Removed => {
                            statements.push(MigrationStatement {
                                sql: format!(
                                    "ALTER TABLE {} {} {};",
                                    table_ref(&tbl.table_name),
                                    drop_foreign_key,
                                    quote_ident_mysql(&fk_diff.name)
                                ),
                                description: crate::tr!(
                                    "db.migration._b8",
                                    name = fk_diff.name,
                                    table_name = tbl.table_name
                                ),
                                is_destructive: false,
                                danger_level: DangerLevel::Medium,
                                target_object: tbl.table_name.clone(),
                            });
                        }
                        DiffType::Identical => {}
                    }
                }
            }
            DiffType::Identical => {}
        }
    }

    // Foreign keys of new tables go last, once every table they point at exists.
    for tbl in diff
        .tables
        .iter()
        .filter(|t| t.diff_type == DiffType::Added)
    {
        for fk in tbl.foreign_keys.iter().filter_map(|f| f.source_fk.as_ref()) {
            statements.push(MigrationStatement {
                sql: format!(
                    "ALTER TABLE {} ADD CONSTRAINT {} FOREIGN KEY ({}) REFERENCES {} ({}){};",
                    table_ref(&tbl.table_name),
                    quote_ident_mysql(&fk.name),
                    quote_ident_mysql(&fk.column_name),
                    referenced_table_sql(engine, fk),
                    quote_ident_mysql(&fk.referenced_column),
                    fk_actions_sql(engine, &fk.delete_rule, &fk.update_rule),
                ),
                description: crate::tr!(
                    "db.migration._b5",
                    name = fk.name,
                    table_name = tbl.table_name
                ),
                is_destructive: false,
                danger_level: DangerLevel::Safe,
                target_object: tbl.table_name.clone(),
            });
        }
    }

    // 2. Process Views
    let source_prefix = format!("{}.", quote_ident_mysql(&diff.source_schema));
    let target_prefix = format!("{}.", quote_ident_mysql(&diff.target_schema));
    for v_diff in &diff.views {
        match v_diff.diff_type {
            DiffType::Added | DiffType::Modified => {
                if let Some(ref def) = v_diff.source_definition {
                    let rewritten_def = if is_sqlserver {
                        rewrite_schema_prefix(engine, def, &diff.source_schema, &diff.target_schema)
                    } else if diff.source_schema != diff.target_schema {
                        def.replace(&source_prefix, &target_prefix)
                    } else {
                        def.clone()
                    };
                    let view_ddl = if matches!(engine, DbEngine::Firebird | DbEngine::SqlServer) {
                        "CREATE OR ALTER VIEW"
                    } else {
                        "CREATE OR REPLACE VIEW"
                    };
                    let sql = if is_sqlserver {
                        sqlserver_view_sql(&v_diff.name, rewritten_def.trim().trim_end_matches(';'))
                    } else {
                        format!(
                            "{view_ddl} {} AS {};",
                            quote_ident_mysql(&v_diff.name),
                            rewritten_def
                        )
                    };
                    statements.push(MigrationStatement {
                        sql,
                        description: crate::tr!("db.migration._b9", name = v_diff.name),
                        is_destructive: false,
                        danger_level: DangerLevel::Safe,
                        target_object: v_diff.name.clone(),
                    });
                }
            }
            DiffType::Removed => {
                let drop_view_ddl = if engine == DbEngine::Firebird {
                    format!("DROP VIEW {};", quote_ident_mysql(&v_diff.name))
                } else {
                    format!("DROP VIEW IF EXISTS {};", table_ref(&v_diff.name))
                };
                statements.push(MigrationStatement {
                    sql: drop_view_ddl,
                    description: crate::tr!("db.migration._b10", name = v_diff.name),
                    is_destructive: false,
                    danger_level: DangerLevel::Medium,
                    target_object: v_diff.name.clone(),
                });
            }
            DiffType::Identical => {}
        }
    }

    let mut full_sql = String::new();
    full_sql.push_str(
        "-- ----------------------------------------------------------------------------\n",
    );
    full_sql.push_str(&format!(
        "-- Migration generated by PyroStudio Schema Diff\n-- Source: {}\n-- Target: {}\n",
        diff.source_schema, diff.target_schema
    ));
    full_sql.push_str(
        "-- ----------------------------------------------------------------------------\n\n",
    );
    // PostgreSQL needs no check switch (it would require a superuser): new
    // foreign keys come after their tables, and the DDL runs in one transaction.
    let transactional = engine.dialect().ddl().transactional_ddl;
    if is_mysql {
        full_sql.push_str("SET FOREIGN_KEY_CHECKS = 0;\n\n");
    } else if engine == DbEngine::Firebird {
        // Firebird has no BEGIN statement; SET TRANSACTION starts the
        // script's single transaction.
        full_sql.push_str("SET TRANSACTION;\n\n");
    } else if is_sqlserver && transactional {
        full_sql.push_str("BEGIN TRANSACTION;\nGO\n\n");
    } else if transactional {
        full_sql.push_str("BEGIN;\n\n");
    }

    // SQL Server runs the script as `GO` batches: `CREATE OR ALTER VIEW`
    // must start its batch, and later statements must see new columns.
    let batch_end = if is_sqlserver { "\nGO" } else { "" };
    for stmt in &statements {
        full_sql.push_str(&format!(
            "-- {}\n{}{batch_end}\n\n",
            stmt.description, stmt.sql
        ));
    }

    if is_mysql {
        full_sql.push_str("SET FOREIGN_KEY_CHECKS = 1;\n");
    } else if is_sqlserver && transactional {
        full_sql.push_str("COMMIT TRANSACTION;\n");
    } else if transactional {
        full_sql.push_str("COMMIT;\n");
    }

    let total = statements.len();

    MigrationPlan {
        source_schema: diff.source_schema.clone(),
        target_schema: diff.target_schema.clone(),
        statements,
        full_sql,
        warnings,
        total_statements: total,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sqlserver_views_are_moved_to_the_target_schema() {
        let _schema = TargetSchemaGuard::set(DbEngine::SqlServer, "dest");
        let definition = rewrite_schema_prefix(
            DbEngine::SqlServer,
            "/* v */ CREATE VIEW [src].[v] WITH SCHEMABINDING AS SELECT a FROM src.t JOIN [src].u ON 1 = 1 WHERE x.src = 1",
            "src",
            "dest",
        );
        assert_eq!(
            sqlserver_view_sql("v", &definition),
            "/* v */ CREATE OR ALTER VIEW [dest].[v] WITH SCHEMABINDING AS SELECT a FROM [dest].t JOIN [dest].u ON 1 = 1 WHERE x.src = 1"
        );
        assert_eq!(
            drop_index_sql(DbEngine::SqlServer, "t", "ix"),
            "DROP INDEX [ix] ON [dest].[t];"
        );
        assert_eq!(
            comparable_sqlserver_view(
                "v",
                "a",
                "-- note\nCREATE VIEW a.v AS SELECT 1 AS x FROM a.t"
            ),
            comparable_sqlserver_view(
                "v",
                "b",
                "CREATE OR ALTER VIEW [b].[v]  AS\n SELECT 1 AS x FROM [b].t;"
            )
        );
    }
    use crate::db::models::{ColumnDiff, ColumnMetadata, DiffType, TableDiff};

    #[test]
    fn test_generate_migration_for_added_column() {
        let diff = SchemaDiffResult {
            source_schema: "prod".to_string(),
            target_schema: "dev".to_string(),
            tables: vec![TableDiff {
                table_name: "customers".to_string(),
                diff_type: DiffType::Modified,
                columns: vec![ColumnDiff {
                    name: "phone".to_string(),
                    diff_type: DiffType::Added,
                    source_column: Some(ColumnMetadata {
                        name: "phone".to_string(),
                        ordinal_position: 3,
                        column_default: None,
                        is_nullable: true,
                        data_type: "varchar".to_string(),
                        column_type: "varchar(30)".to_string(),
                        column_key: "".to_string(),
                        extra: "".to_string(),
                        comment: "".to_string(),
                        collation: None,
                        character_set: None,
                    }),
                    target_column: None,
                    change_details: vec![],
                }],
                indexes: vec![],
                foreign_keys: vec![],
                source_engine: None,
                target_engine: None,
                source_collation: None,
                target_collation: None,
                change_details: vec![],
            }],
            routines: vec![],
            triggers: vec![],
            views: vec![],
            total_differences: 1,
            engine: DbEngine::MySql,
        };

        let plan = generate_migration_plan(&diff);
        assert_eq!(plan.statements.len(), 1);
        assert!(plan.statements[0]
            .sql
            .contains("ALTER TABLE `customers` ADD COLUMN `phone` varchar(30) NULL;"));
    }

    #[test]
    fn test_generate_migration_destructive_and_fks() {
        use crate::db::models::{ForeignKeyDiff, ForeignKeyMetadata};

        let diff = SchemaDiffResult {
            source_schema: "prod".to_string(),
            target_schema: "dev".to_string(),
            tables: vec![
                TableDiff {
                    table_name: "legacy_table".to_string(),
                    diff_type: DiffType::Removed,
                    columns: vec![],
                    indexes: vec![],
                    foreign_keys: vec![],
                    source_engine: None,
                    target_engine: None,
                    source_collation: None,
                    target_collation: None,
                    change_details: vec![],
                },
                TableDiff {
                    table_name: "orders".to_string(),
                    diff_type: DiffType::Modified,
                    columns: vec![],
                    indexes: vec![],
                    foreign_keys: vec![ForeignKeyDiff {
                        name: "fk_orders_user".to_string(),
                        diff_type: DiffType::Added,
                        source_fk: Some(ForeignKeyMetadata {
                            name: "fk_orders_user".to_string(),
                            column_name: "user_id".to_string(),
                            referenced_table: "users".to_string(),
                            referenced_column: "id".to_string(),
                            update_rule: "CASCADE".to_string(),
                            delete_rule: "RESTRICT".to_string(),
                            referenced_schema: None,
                        }),
                        target_fk: None,
                        change_details: vec![],
                    }],
                    source_engine: None,
                    target_engine: None,
                    source_collation: None,
                    target_collation: None,
                    change_details: vec![],
                },
            ],
            routines: vec![],
            triggers: vec![],
            views: vec![],
            total_differences: 2,
            engine: DbEngine::MySql,
        };

        let plan = generate_migration_plan(&diff);
        assert_eq!(plan.statements.len(), 2);
        assert!(plan
            .warnings
            .iter()
            .any(|w| w.contains("Eliminación destructiva")));
        assert!(plan.statements[0].is_destructive);
        assert!(plan.statements[0]
            .sql
            .contains("DROP TABLE IF EXISTS `legacy_table`"));
        assert!(plan.statements[1]
            .sql
            .contains("FOREIGN KEY (`user_id`) REFERENCES `users` (`id`)"));
    }

    fn meta(name: &str, column_type: &str, default: Option<&str>, extra: &str) -> ColumnMetadata {
        ColumnMetadata {
            name: name.to_string(),
            ordinal_position: 1,
            column_default: default.map(str::to_string),
            is_nullable: true,
            data_type: column_type.split('(').next().unwrap_or("").to_string(),
            column_type: column_type.to_string(),
            column_key: "".to_string(),
            extra: extra.to_string(),
            comment: "".to_string(),
            collation: None,
            character_set: None,
        }
    }

    #[test]
    fn column_definitions_use_the_designer_rules() {
        // MariaDB reports string defaults already quoted, with escaped quotes.
        assert_eq!(
            format_column_definition(&meta("estado", "varchar(10)", Some("'o''k'"), "")),
            "`estado` varchar(10) NULL DEFAULT 'o\\'k'"
        );
        // MySQL 8 flags expressions; EXTRA keywords never leak into the SQL.
        let updated = format_column_definition(&meta(
            "updated",
            "timestamp",
            Some("CURRENT_TIMESTAMP"),
            "DEFAULT_GENERATED on update CURRENT_TIMESTAMP",
        ));
        assert_eq!(
            updated,
            "`updated` timestamp NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP"
        );
        assert_eq!(
            format_column_definition(&meta("uid", "char(36)", Some("uuid()"), "")),
            "`uid` char(36) NULL DEFAULT (uuid())"
        );
    }

    #[test]
    fn migration_handles_primary_key_drop_modified_fk_and_cross_schema_views() {
        use crate::db::models::{
            ForeignKeyDiff, ForeignKeyMetadata, IndexDiff, SchemaDiffResult, TableDiff, ViewDiff,
        };

        let diff = SchemaDiffResult {
            source_schema: "prod_db".into(),
            target_schema: "staging_db".into(),
            tables: vec![TableDiff {
                table_name: "orders".into(),
                diff_type: DiffType::Modified,
                columns: vec![],
                indexes: vec![IndexDiff {
                    name: "PRIMARY".into(),
                    diff_type: DiffType::Removed,
                    source_index: None,
                    target_index: None,
                    change_details: vec![],
                }],
                foreign_keys: vec![ForeignKeyDiff {
                    name: "fk_orders_user".into(),
                    diff_type: DiffType::Modified,
                    source_fk: Some(ForeignKeyMetadata {
                        name: "fk_orders_user".into(),
                        column_name: "user_id".into(),
                        referenced_table: "users".into(),
                        referenced_column: "id".into(),
                        update_rule: "CASCADE".into(),
                        delete_rule: "SET NULL".into(),
                        referenced_schema: None,
                    }),
                    target_fk: None,
                    change_details: vec![],
                }],
                source_engine: None,
                target_engine: None,
                source_collation: None,
                target_collation: None,
                change_details: vec![],
            }],
            views: vec![ViewDiff {
                name: "v_active_orders".into(),
                diff_type: DiffType::Modified,
                source_definition: Some("select * from `prod_db`.`orders`".into()),
                target_definition: None,
            }],
            routines: vec![],
            triggers: vec![],
            total_differences: 3,
            engine: DbEngine::MySql,
        };

        let plan = generate_migration_plan(&diff);
        let sqls: Vec<&str> = plan.statements.iter().map(|s| s.sql.as_str()).collect();
        assert!(sqls
            .iter()
            .any(|s| *s == "ALTER TABLE `orders` DROP PRIMARY KEY;"));
        assert!(!sqls.iter().any(|s| s.contains("DROP INDEX `PRIMARY`")));
        // InnoDB requires separate DROP FOREIGN KEY and ADD CONSTRAINT when reusing the same name.
        assert!(sqls
            .iter()
            .any(|s| *s == "ALTER TABLE `orders` DROP FOREIGN KEY `fk_orders_user`;"));
        assert!(sqls
            .iter()
            .any(|s| s.starts_with("ALTER TABLE `orders` ADD CONSTRAINT `fk_orders_user`")));
        assert!(sqls
            .iter()
            .any(|s| s.contains("`staging_db`.`orders`") && !s.contains("`prod_db`.`orders`")));
    }
}
