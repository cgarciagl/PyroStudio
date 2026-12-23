//! Manual-commit mode for editor tabs.
//!
//! A tab that turns auto-commit off reserves one pooled connection with
//! `autocommit = 0`. Every statement of that tab runs on it until the user
//! commits, rolls back or leaves the mode; leaving always rolls back whatever
//! is still pending and returns the connection to the pool clean.

use serde::Serialize;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::sync::Mutex;

use super::backend::{DatabaseBackend, PinnedSession};
use super::error::PyroError;
use super::models::{QueryExecutionResult, ScriptExecutionResult, ScriptStatementResult};
use super::read_only;
use super::safe_mode_gate::{self, ConfirmationStore};
use super::service::{get_session, SafeModeGuard};
use super::ssh::TunnelCore;
use super::ssh_link::{self, LostTransaction};
use super::state::{DbState, SessionBackend};

/// State of a tab's manual transaction, as shown in its toolbar.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ManualTxStatus {
    /// Statements run since the last COMMIT/ROLLBACK.
    pub pending_statements: u32,
    /// When the current transaction started (Unix ms).
    pub started_at_ms: u64,
}

struct TabTransaction {
    /// `None` after the SSH tunnel took the connection down; the next
    /// statement reserves another one.
    session: Option<Box<dyn PinnedSession>>,
    status: ManualTxStatus,
    /// Work lost with the tunnel. Nothing else runs in the tab until the user
    /// has been told, so the rest of a sequence never runs without its start.
    lost: Option<Loss>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Loss {
    pending_statements: u32,
    in_doubt: bool,
}

impl Loss {
    fn error(self) -> PyroError {
        PyroError::Connection(if self.in_doubt {
            crate::tr!("db.ssh.cutCommit").into()
        } else {
            crate::tr!("db.manual_tx.lost", count = self.pending_statements)
        })
    }
}

impl TabTransaction {
    fn is_cut(&self) -> bool {
        self.session
            .as_ref()
            .and_then(|session| session.tunnel_mark())
            .is_some_and(|mark| mark.is_cut())
    }

    /// Forgets the dead connection and remembers what went with it. `running`
    /// is the statement that was being executed, if any.
    fn lose(&mut self, running: Option<&str>) {
        self.session = None;
        let pending_statements = self.status.pending_statements;
        let in_doubt = running.is_some_and(ssh_link::may_commit);
        if pending_statements > 0 || in_doubt {
            self.lost = Some(Loss {
                pending_statements,
                in_doubt,
            });
        }
        self.status = fresh_status();
    }

    /// Fails if the transaction was lost and the user does not know yet.
    fn check_loss(&mut self) -> Result<(), PyroError> {
        if self.is_cut() {
            self.lose(None);
        }
        self.lost.map_or(Ok(()), |loss| Err(loss.error()))
    }

    async fn connection(
        &mut self,
        backend: &SessionBackend,
    ) -> Result<&mut Box<dyn PinnedSession>, PyroError> {
        self.check_loss()?;
        if self.session.is_none() {
            self.session = Some(backend.open_pinned_session().await?);
            self.status = fresh_status();
        }
        Ok(self.session.as_mut().expect("session just reserved"))
    }
}

type Registry = Mutex<HashMap<String, Arc<Mutex<TabTransaction>>>>;

fn registry() -> &'static Registry {
    static REGISTRY: OnceLock<Registry> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(HashMap::new()))
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn fresh_status() -> ManualTxStatus {
    ManualTxStatus {
        pending_statements: 0,
        started_at_ms: now_ms(),
    }
}

async fn tab(tab_id: &str) -> Result<Arc<Mutex<TabTransaction>>, PyroError> {
    registry()
        .lock()
        .await
        .get(tab_id)
        .cloned()
        .ok_or_else(|| PyroError::InvalidOperation(crate::tr!("db.manual_tx.__1").into()))
}

/// Reserves a connection for `tab_id`. Idempotent: an open transaction is kept.
pub async fn begin(tab_id: String, state: &DbState) -> Result<ManualTxStatus, PyroError> {
    if let Ok(existing) = tab(&tab_id).await {
        return Ok(existing.lock().await.status.clone());
    }
    let session = get_session(state).await?;
    let pinned = session.backend.open_pinned_session().await?;
    let status = fresh_status();
    let entry = TabTransaction {
        session: Some(pinned),
        status: status.clone(),
        lost: None,
    };
    let previous = registry()
        .lock()
        .await
        .insert(tab_id, Arc::new(Mutex::new(entry)));
    if let Some(previous) = previous {
        release_entry(previous).await;
    }
    Ok(status)
}

/// Runs `sql` inside the tab's transaction, through the same Safe Mode and
/// read-only checks as a normal execution.
pub async fn execute(
    tab_id: String,
    sql: String,
    database: Option<String>,
    guard: SafeModeGuard,
    state: &DbState,
) -> Result<(QueryExecutionResult, ManualTxStatus), PyroError> {
    let session = get_session(state).await?;
    let engine = session.backend.engine();
    if session.backend.read_only {
        read_only::ensure_read_only_sql_for_engine(&sql, engine)?;
    }
    safe_mode_gate::enforce_for_engine(
        &sql,
        engine,
        guard.enabled,
        session.config.environment.as_deref(),
        guard.confirmation_token.as_deref(),
        ConfirmationStore::global(),
    )?;
    let entry = tab(&tab_id).await?;
    let mut entry = entry.lock().await;
    let is_w = crate::db::state::is_write(&sql);
    let start = std::time::Instant::now();
    let result = entry
        .connection(&session.backend)
        .await?
        .query(&sql, database.as_deref())
        .await;
    if result.is_err() && entry.is_cut() {
        entry.lose(Some(&sql));
    }
    let duration_ms = start.elapsed().as_millis() as u64;

    if is_w {
        let mut audit_entry = crate::db::audit::AuditEntry::new(
            &session.backend.audit_label,
            database.as_deref(),
            &sql,
        );
        audit_entry.duration_ms = duration_ms;
        match &result {
            Ok(res) => {
                audit_entry.affected_rows = Some(res.affected_rows);
                audit_entry.success = true;
            }
            Err(err) => {
                audit_entry.success = false;
                audit_entry.error = Some(err.to_string());
            }
        }
        crate::db::audit::record(audit_entry);
    }

    let result = result?;
    entry.status = next_status(&entry.status, &sql);
    Ok((result, entry.status.clone()))
}

/// Runs a multi-statement script inside the tab's transaction.
pub async fn execute_script(
    tab_id: String,
    sql: String,
    database: Option<String>,
    stop_on_error: Option<bool>,
    guard: SafeModeGuard,
    state: &DbState,
) -> Result<(ScriptExecutionResult, ManualTxStatus), PyroError> {
    let session = get_session(state).await?;
    let engine = session.backend.engine();
    if session.backend.read_only {
        read_only::ensure_read_only_sql_for_engine(&sql, engine)?;
    }
    safe_mode_gate::enforce_for_engine(
        &sql,
        engine,
        guard.enabled,
        session.config.environment.as_deref(),
        guard.confirmation_token.as_deref(),
        ConfirmationStore::global(),
    )?;
    let entry = tab(&tab_id).await?;
    let mut entry = entry.lock().await;

    let statements =
        crate::db::restore::split_sql_statements_for_engine(&sql, session.backend.engine());
    let start = std::time::Instant::now();
    let mut results = Vec::with_capacity(statements.len());
    let mut failed_idx = None;
    let mut overall_error = None;
    let stop_on_err = stop_on_error.unwrap_or(true);
    entry.connection(&session.backend).await?;

    for (idx, stmt_sql) in statements.iter().enumerate() {
        let stmt_start = std::time::Instant::now();
        let Some(connection) = entry.session.as_mut() else {
            break;
        };
        match connection.query(stmt_sql, database.as_deref()).await {
            Ok(res) => {
                entry.status = next_status(&entry.status, stmt_sql);
                results.push(ScriptStatementResult::from_query_result(
                    idx,
                    stmt_sql.clone(),
                    res,
                ));
            }
            Err(err) => {
                let err_msg = err.to_string();
                let is_result = crate::db::safe_mode::returns_result_set(stmt_sql);
                results.push(ScriptStatementResult {
                    statement_index: idx,
                    sql: stmt_sql.clone(),
                    columns: vec![],
                    rows: vec![],
                    affected_rows: 0,
                    execution_time_ms: stmt_start.elapsed().as_millis() as u64,
                    message: format!("Error: {err_msg}"),
                    warning: None,
                    is_result_set: is_result,
                    error: Some(err_msg.clone()),
                });
                failed_idx = Some(idx);
                overall_error = Some(err_msg);
                if entry.is_cut() {
                    entry.lose(Some(stmt_sql));
                    break;
                }
                if stop_on_err {
                    break;
                }
            }
        }
    }

    let total_time_ms = start.elapsed().as_millis() as u64;
    let success = overall_error.is_none();
    let script_res = ScriptExecutionResult {
        statements: results,
        total_time_ms,
        success,
        error: overall_error,
        failed_statement_index: failed_idx,
    };

    let mut audit_entry =
        crate::db::audit::AuditEntry::new(&session.backend.audit_label, database.as_deref(), "");
    audit_entry.duration_ms = total_time_ms;
    if crate::db::state::audit_script_outcome(&mut audit_entry, &script_res) {
        crate::db::audit::record(audit_entry);
    }

    Ok((script_res, entry.status.clone()))
}

/// Status after running `sql`: a COMMIT/ROLLBACK typed in the editor closes
/// the transaction just like the toolbar buttons.
///
/// Comments are ignored and each statement of `sql` is considered (#38):
/// `/* c */ COMMIT;` closes the transaction, while `ROLLBACK TO [SAVEPOINT] sp`
/// only undoes part of it and leaves it open.
fn next_status(current: &ManualTxStatus, sql: &str) -> ManualTxStatus {
    use crate::db::safe_mode::Token;
    let tokens = crate::db::safe_mode::tokenize_sql(sql);
    let mut status = current.clone();
    let mut counted_any = false;
    for statement in tokens.split(|t| matches!(t, Token::Semicolon)) {
        let words: Vec<String> = statement
            .iter()
            .filter_map(|t| match t {
                Token::Word(w) => Some(w.to_ascii_uppercase()),
                _ => None,
            })
            .collect();
        let Some(first) = words.first() else {
            continue;
        };
        counted_any = true;
        let ends_transaction = match first.as_str() {
            "COMMIT" => true,
            "ROLLBACK" => {
                // ROLLBACK [WORK] TO [SAVEPOINT] name keeps the transaction open.
                let rest = if words.get(1).map(String::as_str) == Some("WORK") {
                    words.get(2)
                } else {
                    words.get(1)
                };
                rest.map(String::as_str) != Some("TO")
            }
            _ => false,
        };
        status = if ends_transaction {
            fresh_status()
        } else {
            ManualTxStatus {
                pending_statements: status.pending_statements + 1,
                started_at_ms: status.started_at_ms,
            }
        };
    }
    if !counted_any {
        // Not recognisable as SQL words (e.g. only symbols): still one statement ran.
        status.pending_statements = current.pending_statements + 1;
    }
    status
}

async fn finish(tab_id: &str, statement: &str) -> Result<ManualTxStatus, PyroError> {
    let entry = tab(tab_id).await?;
    let mut entry = entry.lock().await;
    entry.check_loss()?;
    if let Some(connection) = entry.session.as_mut() {
        if let Err(error) = connection.query(statement, None).await {
            if !entry.is_cut() {
                return Err(error);
            }
            entry.lose(Some(statement));
            // A lost connection undoes the work, which is what ROLLBACK asked for.
            if statement == "ROLLBACK" {
                entry.lost = None;
            } else {
                return Err(error);
            }
        }
    }
    entry.status = fresh_status();
    Ok(entry.status.clone())
}

pub async fn commit(tab_id: String) -> Result<ManualTxStatus, PyroError> {
    finish(&tab_id, "COMMIT").await
}

pub async fn rollback(tab_id: String) -> Result<ManualTxStatus, PyroError> {
    finish(&tab_id, "ROLLBACK").await
}

/// Ends the transactions that ran through a tunnel that went down, and
/// returns those that had something to lose.
pub async fn tunnel_cut(core: &Arc<TunnelCore>) -> Vec<LostTransaction> {
    let entries: Vec<_> = registry()
        .lock()
        .await
        .iter()
        .map(|(tab_id, entry)| (tab_id.clone(), entry.clone()))
        .collect();
    let mut lost = Vec::new();
    for (tab_id, entry) in entries {
        // A running statement fails with the tunnel, so this wait is short.
        let mut entry = entry.lock().await;
        let through_tunnel = entry
            .session
            .as_ref()
            .and_then(|session| session.tunnel_mark())
            .is_some_and(|mark| mark.belongs_to(core) && mark.is_cut());
        if through_tunnel {
            entry.lose(None);
        }
        if let Some(loss) = entry.lost {
            lost.push(LostTransaction {
                tab_id,
                pending_statements: loss.pending_statements,
                in_doubt: loss.in_doubt,
            });
        }
    }
    lost
}

/// The user has been told about the loss: the tab can start a new transaction.
pub async fn acknowledge_loss(tab_id: String) -> Result<ManualTxStatus, PyroError> {
    let entry = tab(&tab_id).await?;
    let mut entry = entry.lock().await;
    entry.lost = None;
    Ok(entry.status.clone())
}

/// Leaves manual mode: rolls back pending work and frees the connection.
pub async fn end(tab_id: String) -> Result<(), PyroError> {
    let removed = registry().lock().await.remove(&tab_id);
    if let Some(entry) = removed {
        release_entry(entry).await;
    }
    Ok(())
}

/// Rolls back and frees every tab transaction (disconnect / reconnect).
pub async fn end_all() {
    let entries: Vec<_> = registry().lock().await.drain().map(|(_, e)| e).collect();
    for entry in entries {
        release_entry(entry).await;
    }
}

async fn release_entry(entry: Arc<Mutex<TabTransaction>>) {
    // Wait for any running statement of this tab before releasing.
    drop(entry.lock().await);
    // If an in-flight call still holds the entry, dropping the connection
    // later closes it and the server rolls the transaction back.
    if let Ok(mutex) = Arc::try_unwrap(entry) {
        if let Some(session) = mutex.into_inner().session {
            session.release().await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(pending: u32) -> ManualTxStatus {
        ManualTxStatus {
            pending_statements: pending,
            started_at_ms: 1,
        }
    }

    #[test]
    fn statements_accumulate_in_the_open_transaction() {
        let next = next_status(&status(2), "UPDATE t SET a = 1");
        assert_eq!(next.pending_statements, 3);
        assert_eq!(next.started_at_ms, 1);
    }

    #[test]
    fn commit_or_rollback_typed_in_the_editor_starts_a_new_transaction() {
        assert_eq!(next_status(&status(5), "commit;").pending_statements, 0);
        assert_eq!(next_status(&status(5), "  ROLLBACK").pending_statements, 0);
    }

    #[test]
    fn savepoint_rollback_keeps_transaction_and_comments_are_ignored() {
        // #38
        assert_eq!(
            next_status(&status(5), "ROLLBACK TO SAVEPOINT sp1").pending_statements,
            6
        );
        assert_eq!(
            next_status(&status(5), "rollback work to sp1").pending_statements,
            6
        );
        assert_eq!(
            next_status(&status(5), "/* c */ COMMIT;").pending_statements,
            0
        );
        assert_eq!(
            next_status(&status(5), "-- note\nROLLBACK").pending_statements,
            0
        );
        assert_eq!(
            next_status(&status(5), "ROLLBACK WORK").pending_statements,
            0
        );
    }

    fn lose(pending: u32, running: Option<&str>) -> TabTransaction {
        let mut entry = TabTransaction {
            session: None,
            status: status(pending),
            lost: None,
        };
        entry.lose(running);
        entry
    }

    #[test]
    fn a_lost_transaction_blocks_the_tab_until_the_user_knows() {
        let mut entry = lose(3, Some("UPDATE t SET a = 1"));
        assert_eq!(
            entry.lost,
            Some(Loss {
                pending_statements: 3,
                in_doubt: false
            })
        );
        assert_eq!(entry.status.pending_statements, 0);
        assert!(entry.check_loss().is_err());
        entry.lost = None;
        assert!(entry.check_loss().is_ok());
    }

    #[test]
    fn a_cut_during_commit_is_in_doubt_and_an_empty_transaction_loses_nothing() {
        assert!(lose(2, Some("COMMIT")).lost.unwrap().in_doubt);
        assert!(lose(0, Some("SELECT 1")).lost.is_none());
        assert!(lose(0, None).lost.is_none());
    }
}
