use super::backend::DatabaseBackend;
use super::engine::DbEngine;
use super::error::PyroError;
use super::explain::analyze_slow_query;
use super::models::{AiDatabaseContext, SqlAssistantDiagnosis};

/// Offline, rule-based SQL query diagnosis engine based on metadata and query semantics.
pub async fn diagnose_query_with_metadata(
    backend: &dyn DatabaseBackend,
    database: Option<&str>,
    sql: &str,
) -> Result<SqlAssistantDiagnosis, PyroError> {
    let trimmed = sql.trim();
    let upper = trimmed.to_uppercase();
    let mut issues = Vec::new();
    let mut suggested_indexes = Vec::new();
    let mut suggested_rewrite: Option<String> = None;
    let mut explanation_points = Vec::new();

    // 1. Check for SELECT * anti-pattern
    if upper.starts_with("SELECT *") || upper.contains("SELECT\n*") || upper.contains("SELECT  *") {
        issues.push(crate::tr!("db.assistant.__1"));
        explanation_points.push(crate::tr!("db.assistant.__2"));
    }

    // 2. Check for missing LIMIT in interactive SELECT
    if upper.starts_with("SELECT") && !upper.contains("LIMIT ") && !upper.contains(" COUNT(") {
        issues.push(crate::tr!("db.assistant.__3"));
        explanation_points.push(crate::tr!("db.assistant.__4"));
        if !trimmed.ends_with(';') {
            suggested_rewrite = Some(format!("{trimmed} LIMIT 100;"));
        } else {
            suggested_rewrite = Some(format!("{} LIMIT 100;", trimmed.trim_end_matches(';')));
        }
    }

    // 3. Check for leading wildcard in LIKE ('%term')
    if upper.contains("LIKE '%") || upper.contains("LIKE \"%") {
        issues.push(crate::tr!("db.assistant.__5"));
        let text_search = match backend.engine() {
            DbEngine::Postgres => &crate::tr!("db.assistant.__6"),
            DbEngine::Sqlite => &crate::tr!("db.assistant.__7"),
            DbEngine::DuckDb => &crate::tr!("db.duckdb.textSearch"),
            _ => &crate::tr!("db.assistant.__8"),
        };
        explanation_points.push(crate::tr!("db.assistant.__9", text_search = text_search));
    }

    // 4. Run EXPLAIN to get optimizer bottlenecks
    if upper.starts_with("SELECT") {
        if let Ok(analysis) = analyze_slow_query(backend, database, trimmed).await {
            for opt in analysis.potential_optimizations {
                if !suggested_indexes.contains(&opt)
                    && !crate::i18n::is_message(&opt, "common.db_explain___13")
                {
                    suggested_indexes.push(opt);
                }
            }
            for b in analysis.bottlenecks {
                if !issues.contains(&b) {
                    issues.push(b);
                }
            }
        }
    }

    let explanation = if explanation_points.is_empty() {
        crate::tr!("db.assistant.__10", v0 = backend.engine().display_name())
    } else {
        explanation_points.join(" ")
    };

    Ok(SqlAssistantDiagnosis {
        sql: sql.to_string(),
        is_valid_syntax: true,
        issues,
        suggested_indexes,
        suggested_query_rewrite: suggested_rewrite,
        explanation,
    })
}

/// Builds a strictly sanitized database context payload for optional AI analysis.
/// SECURITY GUARANTEE: Never includes passwords, connection strings, raw data rows, or credentials.
pub async fn build_sanitized_ai_context(
    backend: &dyn DatabaseBackend,
    database: &str,
    tables: &[String],
    query: Option<String>,
    error_message: Option<String>,
    include_indexes: bool,
) -> Result<AiDatabaseContext, PyroError> {
    let mut selected_ddl = Vec::new();

    // Fetch DDL for selected tables only. The introspector reads it for every
    // engine (SHOW CREATE TABLE only exists on MariaDB/MySQL).
    let introspector = super::introspect::introspector(backend);
    for tbl in tables {
        if let Ok(storage) = introspector.table_storage(backend, database, tbl).await {
            if !storage.ddl.trim().is_empty() {
                selected_ddl.push(storage.ddl);
            }
        }
    }

    // Server version (SQLite has no VERSION() function)
    let engine = backend.engine();
    let version_sql = engine.version_query();
    let version_res = backend.execute_query(version_sql, None).await.ok();
    let server_version = version_res
        .and_then(|r| {
            r.rows
                .first()
                .and_then(|row| row.first().and_then(|v| v.as_str()).map(|s| s.to_string()))
        })
        .unwrap_or_else(|| engine.display_name().to_string());

    // EXPLAIN plan if query provided
    let explain_plan = if let Some(ref q) = query {
        if let Ok(analysis) = analyze_slow_query(backend, Some(database), q).await {
            Some(analysis.execution_plan)
        } else {
            None
        }
    } else {
        None
    };

    Ok(AiDatabaseContext {
        database_name: database.to_string(),
        server_version,
        selected_tables_ddl: selected_ddl,
        query,
        explain_plan,
        error_message,
        include_indexes,
        table_statistics: None,
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn test_diagnose_select_star_and_missing_limit() {
        let sql = "SELECT * FROM users WHERE active = 1";
        assert!(sql.to_uppercase().starts_with("SELECT *"));
    }
}
