use futures_util::future::{BoxFuture, FutureExt};
use std::sync::Arc;
use tokio::sync::RwLock;

use super::audit::{self, AuditEntry};
use super::backend::{
    AppendRows, BackendTransaction, DatabaseBackend, DirectBackend, EngineError, PinnedSession,
    RowStream, TableTransactionality, TransferRowStream, TunnelBackend,
};
use super::engine::DbEngine;
use super::error::PyroError;
use super::models::{
    CellUpdateRequest, ConnectionConfig, DeleteRowRequest, QueryExecutionResult,
    ScriptExecutionResult, ServerInfo,
};
use super::param_query::ParamQuery;
use super::read_only;
use super::sql_utils::quote_ident_mysql;
use std::time::Instant;

/// Statements that change data or schema (everything a read-only connection rejects).
pub(crate) fn is_write(sql: &str) -> bool {
    read_only::ensure_read_only_sql(sql).is_err()
}
use super::duckdb::DuckDbBackend;
use super::firebird::backend::FirebirdBackend;
use super::oracle::OracleBackend;
use super::postgres::PostgresBackend;
use super::sqlite::SqliteBackend;
use super::sqlserver::SqlServerBackend;
use super::ssh::SshTunnel;
use super::ssh_link::{self, Interrupted, TunnelMark};

#[derive(Clone)]
pub enum SessionTransport {
    Direct(DirectBackend),
    Tunnel(Box<TunnelBackend>),
    Ssh {
        backend: DirectBackend,
        tunnel: SshTunnel,
    },
    Sqlite(SqliteBackend),
    DuckDb(DuckDbBackend),
    /// PostgreSQL pool, optionally behind an SSH tunnel kept alive with it.
    Postgres {
        backend: PostgresBackend,
        tunnel: Option<SshTunnel>,
    },
    /// Oracle connections, optionally behind an SSH tunnel kept alive with them.
    Oracle {
        backend: OracleBackend,
        tunnel: Option<SshTunnel>,
    },
    /// Firebird connections, optionally behind an SSH tunnel kept alive with them.
    Firebird {
        backend: FirebirdBackend,
        tunnel: Option<SshTunnel>,
    },
    /// SQL Server connections, optionally behind an SSH tunnel kept alive with them.
    SqlServer {
        backend: SqlServerBackend,
        tunnel: Option<SshTunnel>,
    },
}

impl SessionTransport {
    /// Backend that actually runs the statements, whatever the transport.
    fn active(&self) -> &dyn DatabaseBackend {
        match self {
            Self::Direct(backend) => backend,
            Self::Tunnel(backend) => backend.as_ref(),
            Self::Ssh { backend, .. } => backend,
            Self::Sqlite(backend) => backend,
            Self::DuckDb(backend) => backend,
            Self::Postgres { backend, .. } => backend,
            Self::Oracle { backend, .. } => backend,
            Self::Firebird { backend, .. } => backend,
            Self::SqlServer { backend, .. } => backend,
        }
    }

    pub fn ssh_tunnel(&self) -> Option<&SshTunnel> {
        match self {
            Self::Ssh { tunnel, .. } => Some(tunnel),
            Self::Postgres { tunnel, .. }
            | Self::Oracle { tunnel, .. }
            | Self::Firebird { tunnel, .. }
            | Self::SqlServer { tunnel, .. } => tunnel.as_ref(),
            Self::Direct(_) | Self::Tunnel(_) | Self::Sqlite(_) | Self::DuckDb(_) => None,
        }
    }

    /// When the tunnel goes down its connections are dead: forgets the idle
    /// ones (sqlx checks its own) and ends the manual transactions of the tabs.
    fn follow_tunnel(&self) {
        let Some(tunnel) = self.ssh_tunnel() else {
            return;
        };
        match self {
            Self::Oracle { backend, .. } => {
                let backend = backend.clone();
                tunnel.on_cut(move || backend.forget_idle());
            }
            Self::Firebird { backend, .. } => {
                let backend = backend.clone();
                tunnel.on_cut(move || backend.forget_idle());
            }
            Self::SqlServer { backend, .. } => {
                let backend = backend.clone();
                tunnel.on_cut(move || backend.forget_idle());
            }
            _ => {}
        }
        let core = Arc::downgrade(tunnel.core());
        tunnel.on_cut(move || {
            if let Some(core) = core.upgrade() {
                tokio::spawn(async move {
                    ssh_link::announce_lost_transactions(super::manual_tx::tunnel_cut(&core).await);
                });
            }
        });
    }
}

/// Backend of the active session: the transport plus the connection-level
/// guards every caller goes through (read-only connections, audit log).
#[derive(Clone)]
pub struct SessionBackend {
    pub transport: SessionTransport,
    pub read_only: bool,
    /// Connection name written to the audit log.
    pub audit_label: String,
}

/// Runs `operation` and appends its outcome to the audit log if `inspect` returns `true`.
async fn audited_with<T>(
    mut entry: AuditEntry,
    operation: BoxFuture<'_, Result<T, PyroError>>,
    inspect: impl FnOnce(&T, &mut AuditEntry) -> bool,
) -> Result<T, PyroError> {
    let start = Instant::now();
    let result = operation.await;
    entry.duration_ms = start.elapsed().as_millis() as u64;
    match &result {
        Ok(value) => {
            if !inspect(value, &mut entry) {
                return result;
            }
        }
        Err(error) => {
            entry.success = false;
            entry.error = Some(error.to_string());
        }
    }
    audit::record(entry);
    result
}

/// Runs `operation` and appends its outcome to the audit log.
async fn audited<T>(
    entry: AuditEntry,
    operation: BoxFuture<'_, Result<T, PyroError>>,
    affected_rows: impl FnOnce(&T) -> Option<u64>,
) -> Result<T, PyroError> {
    audited_with(entry, operation, |value, entry| {
        entry.affected_rows = affected_rows(value);
        true
    })
    .await
}

/// Updates `entry` with only the executed write statements from `res`.
/// Returns `true` if any write statements were executed and should be recorded,
/// or `false` if no writes were executed (in which case nothing should be recorded).
pub(crate) fn audit_script_outcome(entry: &mut AuditEntry, res: &ScriptExecutionResult) -> bool {
    let mut executed_writes = Vec::new();
    let mut total_affected = 0u64;

    for stmt in &res.statements {
        if is_write(&stmt.sql) {
            total_affected += stmt.affected_rows;
            if let Some(err) = &stmt.error {
                executed_writes.push(crate::tr!("db.state.__1", sql = stmt.sql, err = err));
            } else if res.failed_statement_index == Some(stmt.statement_index) && !res.success {
                let err_msg = res.error.as_deref().unwrap_or("error");
                executed_writes.push(crate::tr!(
                    "db.state.__2",
                    sql = stmt.sql,
                    err_msg = err_msg
                ));
            } else {
                executed_writes.push(stmt.sql.clone());
            }
        }
    }

    if executed_writes.is_empty() {
        return false;
    }

    entry.sql = audit::truncate(&executed_writes.join(";\n"));
    entry.affected_rows = Some(total_affected);
    if res.success {
        entry.success = true;
        entry.error = None;
    } else {
        entry.success = false;
        entry.error = res
            .error
            .clone()
            .or_else(|| Some(crate::tr!("db.state.__3")));
    }
    true
}

/// Transaction opened through `begin_transaction` (Excel/CSV import...). It writes a
/// single audit entry when it ends, so a large import does not flood the log with
/// one line per row.
struct AuditedTransaction {
    inner: Option<Box<dyn BackendTransaction>>,
    entry: Option<AuditEntry>,
    start: Instant,
    statements: usize,
    first_sql: Option<String>,
    rows: u64,
    last_error: Option<String>,
    mark: Option<TunnelMark>,
}

impl AuditedTransaction {
    fn new(inner: Box<dyn BackendTransaction>, label: &str, mark: Option<TunnelMark>) -> Self {
        Self {
            mark,
            inner: Some(inner),
            entry: Some(AuditEntry::new(label, None, "")),
            start: Instant::now(),
            statements: 0,
            first_sql: None,
            rows: 0,
            last_error: None,
        }
    }

    /// Records the summary once; `outcome` is the commit/rollback error, if any.
    fn finish(&mut self, committed: bool, outcome: Option<String>) {
        let Some(mut entry) = self.entry.take() else {
            return;
        };
        if self.statements == 0 {
            return;
        }
        let end = if committed { "COMMIT" } else { "ROLLBACK" };
        let first = self.first_sql.as_deref().unwrap_or("");
        entry.sql = audit::truncate(&crate::tr!(
            "db.state.__4",
            statements = self.statements,
            end = end,
            first = first
        ));
        entry.affected_rows = Some(self.rows);
        entry.duration_ms = self.start.elapsed().as_millis() as u64;
        let error = outcome.or_else(|| {
            (!committed).then(|| {
                self.last_error
                    .clone()
                    .unwrap_or_else(|| crate::tr!("db.state.__5"))
            })
        });
        entry.success = error.is_none();
        entry.error = error;
        audit::record(entry);
    }
}

impl BackendTransaction for AuditedTransaction {
    fn execute<'a>(&'a mut self, query: &'a ParamQuery) -> BoxFuture<'a, Result<u64, EngineError>> {
        async move {
            let inner = self.inner.as_mut().expect("transaction already finished");
            let result = ssh_link::explained(
                self.mark.as_ref(),
                Interrupted::InTransaction,
                inner.execute(query),
            )
            .await;
            self.statements += 1;
            if self.first_sql.is_none() {
                self.first_sql = Some(query.sql().to_string());
            }
            match &result {
                Ok(rows) => self.rows += rows,
                Err(error) => self.last_error = Some(error.message.clone()),
            }
            result
        }
        .boxed()
    }

    fn commit(mut self: Box<Self>) -> BoxFuture<'static, Result<(), EngineError>> {
        let inner = self.inner.take().expect("transaction already finished");
        async move {
            let result =
                ssh_link::explained(self.mark.as_ref(), Interrupted::Commit, inner.commit()).await;
            self.finish(
                result.is_ok(),
                result.as_ref().err().map(|e| e.message.clone()),
            );
            result
        }
        .boxed()
    }

    fn rollback(mut self: Box<Self>) -> BoxFuture<'static, Result<(), EngineError>> {
        let inner = self.inner.take().expect("transaction already finished");
        async move {
            let result = inner.rollback().await;
            self.finish(false, None);
            result
        }
        .boxed()
    }
}

impl Drop for AuditedTransaction {
    /// Dropped without commit: the engine rolls it back.
    fn drop(&mut self) {
        self.finish(false, None);
    }
}

impl SessionBackend {
    pub fn new(transport: SessionTransport, read_only: bool, audit_label: String) -> Self {
        transport.follow_tunnel();
        Self {
            transport,
            read_only,
            audit_label,
        }
    }

    fn tunnel(&self) -> Option<&SshTunnel> {
        self.transport.ssh_tunnel()
    }

    /// Whether the statements go through the PHP tunnel, which limits each answer.
    pub fn is_http_tunnel(&self) -> bool {
        matches!(self.transport, SessionTransport::Tunnel(_))
    }

    fn audit_entry(&self, database: Option<&str>, sql: &str) -> AuditEntry {
        AuditEntry::new(&self.audit_label, database, sql)
    }

    fn active(&self) -> &dyn DatabaseBackend {
        self.transport.active()
    }

    fn guard_sql(&self, sql: &str) -> Result<(), PyroError> {
        if self.read_only {
            read_only::ensure_read_only_sql_for_engine(sql, self.active().engine())?;
        }
        Ok(())
    }

    fn guard_write(&self, operation: &str) -> Result<(), PyroError> {
        if self.read_only {
            return Err(read_only::read_only_error(operation));
        }
        Ok(())
    }
}

impl DatabaseBackend for SessionBackend {
    fn engine(&self) -> DbEngine {
        self.active().engine()
    }

    fn execute_query<'a>(
        &'a self,
        sql: &'a str,
        database: Option<&'a str>,
    ) -> BoxFuture<'a, Result<QueryExecutionResult, PyroError>> {
        if let Err(error) = self.guard_sql(sql) {
            return async move { Err(error) }.boxed();
        }
        let operation = ssh_link::guarded(
            self.tunnel(),
            Interrupted::of(sql),
            self.active().execute_query(sql, database),
        )
        .boxed();
        if !is_write(sql) {
            return operation;
        }
        let entry = self.audit_entry(database, sql);
        audited(entry, operation, |r| Some(r.affected_rows)).boxed()
    }

    fn execute_query_cancellable<'a>(
        &'a self,
        sql: &'a str,
        database: Option<&'a str>,
        query_id: Option<&'a str>,
    ) -> BoxFuture<'a, Result<QueryExecutionResult, PyroError>> {
        if let Err(error) = self.guard_sql(sql) {
            return async move { Err(error) }.boxed();
        }
        let operation = ssh_link::guarded(
            self.tunnel(),
            Interrupted::of(sql),
            self.active()
                .execute_query_cancellable(sql, database, query_id),
        )
        .boxed();
        if !is_write(sql) {
            return operation;
        }
        let entry = self.audit_entry(database, sql);
        audited(entry, operation, |r| Some(r.affected_rows)).boxed()
    }

    fn execute_batch<'a>(
        &'a self,
        queries: &'a [&'a str],
        database: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Vec<QueryExecutionResult>, PyroError>> {
        if let Err(error) = queries.iter().try_for_each(|sql| self.guard_sql(sql)) {
            return async move { Err(error) }.boxed();
        }
        let writes: Vec<&str> = queries.iter().copied().filter(|q| is_write(q)).collect();
        let what = if writes.is_empty() {
            Interrupted::Read
        } else {
            Interrupted::Write
        };
        let operation = ssh_link::guarded(
            self.tunnel(),
            what,
            self.active().execute_batch(queries, database),
        )
        .boxed();
        if writes.is_empty() {
            return operation;
        }
        let entry = self.audit_entry(database, &writes.join(";\n"));
        audited(entry, operation, |results| {
            Some(results.iter().map(|r| r.affected_rows).sum())
        })
        .boxed()
    }

    fn execute_script<'a>(
        &'a self,
        statements: &'a [String],
        database: Option<&'a str>,
        query_id: Option<&'a str>,
        stop_on_error: bool,
    ) -> BoxFuture<'a, Result<ScriptExecutionResult, PyroError>> {
        if let Err(error) = statements.iter().try_for_each(|sql| self.guard_sql(sql)) {
            return async move { Err(error) }.boxed();
        }
        let has_writes = statements.iter().any(|q| is_write(q));
        let operation = ssh_link::guarded_script(
            self.tunnel(),
            has_writes,
            self.active()
                .execute_script(statements, database, query_id, stop_on_error),
        )
        .boxed();
        if !has_writes {
            return operation;
        }
        let entry = self.audit_entry(database, "");
        audited_with(entry, operation, |res, entry| {
            audit_script_outcome(entry, res)
        })
        .boxed()
    }

    fn cancel_query<'a>(&'a self, query_id: &'a str) -> BoxFuture<'a, Result<bool, PyroError>> {
        self.active().cancel_query(query_id)
    }

    fn update_cell<'a>(
        &'a self,
        req: &'a CellUpdateRequest,
    ) -> BoxFuture<'a, Result<(), PyroError>> {
        if let Err(error) = self.guard_write(&crate::tr!("db.state.__6")) {
            return async move { Err(error) }.boxed();
        }
        let description = crate::tr!(
            "db.state.__7",
            v0 = quote_ident_mysql(&req.database),
            v1 = quote_ident_mysql(&req.table),
            v2 = quote_ident_mysql(&req.column_name)
        );
        let entry = self.audit_entry(Some(&req.database), &description);
        let operation = ssh_link::guarded(
            self.tunnel(),
            Interrupted::Write,
            self.active().update_cell(req),
        )
        .boxed();
        audited(entry, operation, |_| Some(1)).boxed()
    }

    fn delete_row<'a>(&'a self, req: &'a DeleteRowRequest) -> BoxFuture<'a, Result<(), PyroError>> {
        if let Err(error) = self.guard_write(&crate::tr!("db.state._b1")) {
            return async move { Err(error) }.boxed();
        }
        let description = format!(
            "-- borrado en grid\nDELETE FROM {}.{} …",
            quote_ident_mysql(&req.database),
            quote_ident_mysql(&req.table)
        );
        let entry = self.audit_entry(Some(&req.database), &description);
        let operation = ssh_link::guarded(
            self.tunnel(),
            Interrupted::Write,
            self.active().delete_row(req),
        )
        .boxed();
        audited(entry, operation, |_| Some(1)).boxed()
    }

    fn execute_transaction<'a>(
        &'a self,
        statements: &'a [String],
        database: Option<&'a str>,
    ) -> BoxFuture<'a, Result<usize, PyroError>> {
        if let Err(error) = self.guard_write(&crate::tr!("db.state.__8")) {
            return async move { Err(error) }.boxed();
        }
        let entry = self.audit_entry(database, &statements.join(";\n"));
        let operation = ssh_link::guarded(
            self.tunnel(),
            Interrupted::Write,
            self.active().execute_transaction(statements, database),
        )
        .boxed();
        audited(entry, operation, |count| Some(*count as u64)).boxed()
    }

    fn stream_rows<'a>(
        &'a self,
        sql: &'a str,
        database: Option<&'a str>,
    ) -> BoxFuture<'a, Result<RowStream, EngineError>> {
        if let Err(error) = self.guard_sql(sql) {
            return async move { Err(error.into()) }.boxed();
        }
        ssh_link::guarded(
            self.tunnel(),
            Interrupted::of(sql),
            self.active().stream_rows(sql, database),
        )
        .boxed()
    }

    fn appends_rows(&self) -> bool {
        self.active().appends_rows()
    }

    fn append_rows<'a>(
        &'a self,
        database: Option<&'a str>,
        rows: AppendRows,
    ) -> BoxFuture<'a, Result<(), PyroError>> {
        if let Err(error) = self.guard_sql(&format!("INSERT INTO {}", rows.table)) {
            return async move { Err(error) }.boxed();
        }
        self.active().append_rows(database, rows)
    }

    fn stream_transfer_rows<'a>(
        &'a self,
        sql: &'a str,
        database: Option<&'a str>,
    ) -> BoxFuture<'a, Result<TransferRowStream, EngineError>> {
        if let Err(error) = self.guard_sql(sql) {
            return async move { Err(error.into()) }.boxed();
        }
        ssh_link::guarded(
            self.tunnel(),
            Interrupted::of(sql),
            self.active().stream_transfer_rows(sql, database),
        )
        .boxed()
    }

    fn explain_plan<'a>(
        &'a self,
        sql: &'a str,
    ) -> BoxFuture<'a, Result<(Option<String>, Option<String>), PyroError>> {
        if let Err(error) = self.guard_sql(sql) {
            return async move { Err(error) }.boxed();
        }
        ssh_link::guarded(
            self.tunnel(),
            Interrupted::of(sql),
            self.active().explain_plan(sql),
        )
        .boxed()
    }

    fn supports_transactions(&self) -> bool {
        self.active().supports_transactions()
    }

    fn begin_transaction(&self) -> BoxFuture<'_, Result<Box<dyn BackendTransaction>, EngineError>> {
        if let Err(error) = self.guard_write(&crate::tr!("db.state.__8")) {
            return async move { Err(error.into()) }.boxed();
        }
        let label = self.audit_label.clone();
        async move {
            let mark = ssh_link::ready(self.tunnel()).await?;
            let inner = ssh_link::explained(
                mark.as_ref(),
                Interrupted::InTransaction,
                self.active().begin_transaction(),
            )
            .await?;
            Ok(Box::new(AuditedTransaction::new(inner, &label, mark))
                as Box<dyn BackendTransaction>)
        }
        .boxed()
    }

    fn execute_params<'a>(
        &'a self,
        query: &'a ParamQuery,
    ) -> BoxFuture<'a, Result<u64, EngineError>> {
        if let Err(error) = self.guard_write(&crate::tr!("db.state.__9")) {
            return async move { Err(error.into()) }.boxed();
        }
        let mut entry = self.audit_entry(None, query.sql());
        let operation = ssh_link::guarded(
            self.tunnel(),
            Interrupted::Write,
            self.active().execute_params(query),
        );
        async move {
            let start = Instant::now();
            let result = operation.await;
            entry.duration_ms = start.elapsed().as_millis() as u64;
            match &result {
                Ok(rows) => entry.affected_rows = Some(*rows),
                Err(error) => {
                    entry.success = false;
                    entry.error = Some(error.to_string());
                }
            }
            audit::record(entry);
            result
        }
        .boxed()
    }

    fn table_transactionality<'a>(
        &'a self,
        database: &'a str,
        table: &'a str,
    ) -> BoxFuture<'a, Result<TableTransactionality, EngineError>> {
        ssh_link::guarded(
            self.tunnel(),
            Interrupted::Read,
            self.active().table_transactionality(database, table),
        )
        .boxed()
    }

    fn open_pinned_session(&self) -> BoxFuture<'_, Result<Box<dyn PinnedSession>, PyroError>> {
        // Statements on a pinned session are guarded by `manual_tx`, which
        // checks read-only connections before running them.
        ssh_link::reserve(self.tunnel(), true, self.active().open_pinned_session()).boxed()
    }

    fn open_snapshot_session(&self) -> BoxFuture<'_, Result<Box<dyn PinnedSession>, PyroError>> {
        ssh_link::reserve(self.tunnel(), false, self.active().open_snapshot_session()).boxed()
    }

    // Without this, restores and transfers fell back to the shared pool: the
    // `FOREIGN_KEY_CHECKS = 0` landed on one pooled connection (and stayed
    // there) while the statements ran on others.
    fn open_dedicated_session(&self) -> BoxFuture<'_, Result<Box<dyn PinnedSession>, PyroError>> {
        if let Err(error) = self.guard_write(&crate::tr!("db.state.__10")) {
            return async move { Err(error) }.boxed();
        }
        ssh_link::reserve(self.tunnel(), false, self.active().open_dedicated_session()).boxed()
    }

    fn acquire_background_slot(
        &self,
    ) -> BoxFuture<'_, Result<crate::db::backend::BackgroundSlotGuard, PyroError>> {
        self.active().acquire_background_slot()
    }

    fn pool_stats(&self) -> Option<crate::db::models::PoolStats> {
        self.active().pool_stats()
    }

    fn close<'a>(&'a self) -> BoxFuture<'a, ()> {
        if let Some(tunnel) = self.tunnel() {
            let close_pool = self.active().close();
            tunnel.close();
            return close_pool;
        }
        self.active().close()
    }
}

#[derive(Clone)]
pub struct ActiveSession {
    pub backend: SessionBackend,
    pub config: ConnectionConfig,
    pub server_info: ServerInfo,
}

#[derive(Clone, Default)]
pub struct DbState {
    pub session: Arc<RwLock<Option<ActiveSession>>>,
}

impl DbState {
    pub fn new() -> Self {
        Self {
            session: Arc::new(RwLock::new(None)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::models::ScriptStatementResult;

    /// Names of the `fn` items declared directly inside the block that starts
    /// at `header` in `source`.
    fn block_fns(source: &str, header: &str) -> std::collections::BTreeSet<String> {
        let start = source.find(header).expect("block header");
        let open = start + source[start..].find('{').expect("opening brace");
        let mut depth = 0usize;
        let mut end = open;
        for (offset, ch) in source[open..].char_indices() {
            match ch {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        end = open + offset;
                        break;
                    }
                }
                _ => {}
            }
        }
        source[open..end]
            .lines()
            .filter_map(|line| line.strip_prefix("    fn "))
            .filter_map(|rest| rest.split(['<', '(']).next())
            .map(str::to_string)
            .collect()
    }

    /// A trait default left in place on the wrapper silently hides the
    /// engine's own implementation (the Firebird/SQL Server plan was lost
    /// this way), so `SessionBackend` must forward every method.
    #[test]
    fn session_backend_forwards_every_backend_method() {
        let trait_fns = block_fns(include_str!("backend.rs"), "pub trait DatabaseBackend");
        let session_fns = block_fns(
            include_str!("state.rs"),
            "impl DatabaseBackend for SessionBackend",
        );
        let missing: Vec<_> = trait_fns.difference(&session_fns).collect();
        assert!(missing.is_empty(), "SessionBackend no reenvía: {missing:?}");
    }

    #[test]
    fn audit_script_outcome_with_failure_and_stop_on_error_records_failure_and_omits_subsequent() {
        let mut entry = AuditEntry::new("test_conn", Some("mydb"), "");
        let res = ScriptExecutionResult {
            statements: vec![
                ScriptStatementResult {
                    statement_index: 0,
                    sql: "INSERT INTO users (id) VALUES (1);".into(),
                    columns: vec![],
                    rows: vec![],
                    affected_rows: 1,
                    execution_time_ms: 5,
                    message: "1 row affected".into(),
                    warning: None,
                    is_result_set: false,
                    error: None,
                },
                ScriptStatementResult {
                    statement_index: 1,
                    sql: "UPDATE users SET name = 'x' WHERE id = 1;".into(),
                    columns: vec![],
                    rows: vec![],
                    affected_rows: 0,
                    execution_time_ms: 2,
                    message: "Error: Column 'name' not found".into(),
                    warning: None,
                    is_result_set: false,
                    error: Some("Column 'name' not found".into()),
                },
            ],
            total_time_ms: 7,
            success: false,
            error: Some("Column 'name' not found".into()),
            failed_statement_index: Some(1),
        };

        let recorded = audit_script_outcome(&mut entry, &res);
        assert!(recorded);
        assert!(!entry.success, "Debe registrarse como fallido");
        assert_eq!(entry.error.as_deref(), Some("Column 'name' not found"));
        assert_eq!(entry.affected_rows, Some(1));
        assert!(entry.sql.contains("INSERT INTO users (id) VALUES (1);"));
        assert!(entry.sql.contains(
            "UPDATE users SET name = 'x' WHERE id = 1; -- [FALLÓ: Column 'name' not found]"
        ));
        assert!(
            !entry.sql.contains("DELETE FROM users"),
            "Sentencias posteriores no ejecutadas no deben figurar"
        );
    }

    #[test]
    fn audit_script_outcome_success_filters_reads_and_keeps_writes() {
        let mut entry = AuditEntry::new("test_conn", Some("mydb"), "");
        let res = ScriptExecutionResult {
            statements: vec![
                ScriptStatementResult {
                    statement_index: 0,
                    sql: "SELECT 1;".into(),
                    columns: vec![],
                    rows: vec![],
                    affected_rows: 0,
                    execution_time_ms: 1,
                    message: "".into(),
                    warning: None,
                    is_result_set: true,
                    error: None,
                },
                ScriptStatementResult {
                    statement_index: 1,
                    sql: "INSERT INTO logs VALUES ('ok');".into(),
                    columns: vec![],
                    rows: vec![],
                    affected_rows: 1,
                    execution_time_ms: 2,
                    message: "1 row affected".into(),
                    warning: None,
                    is_result_set: false,
                    error: None,
                },
            ],
            total_time_ms: 3,
            success: true,
            error: None,
            failed_statement_index: None,
        };

        let recorded = audit_script_outcome(&mut entry, &res);
        assert!(recorded);
        assert!(entry.success);
        assert!(entry.error.is_none());
        assert_eq!(entry.sql, "INSERT INTO logs VALUES ('ok');");
        assert_eq!(entry.affected_rows, Some(1));
    }

    #[test]
    fn audit_script_outcome_all_reads_returns_false() {
        let mut entry = AuditEntry::new("test_conn", Some("mydb"), "");
        let res = ScriptExecutionResult {
            statements: vec![ScriptStatementResult {
                statement_index: 0,
                sql: "SELECT 1;".into(),
                columns: vec![],
                rows: vec![],
                affected_rows: 0,
                execution_time_ms: 1,
                message: "".into(),
                warning: None,
                is_result_set: true,
                error: None,
            }],
            total_time_ms: 1,
            success: true,
            error: None,
            failed_statement_index: None,
        };

        let recorded = audit_script_outcome(&mut entry, &res);
        assert!(
            !recorded,
            "Scripts sin escrituras ejecutadas no deben generar registro de auditoría"
        );
    }
}
