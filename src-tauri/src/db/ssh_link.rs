//! What the rest of the app sees of an SSH tunnel that goes down and comes
//! back (`ssh.rs` reopens it): statements wait for it, one that was running
//! gets an error saying what is known about it, and the UI is told.
//!
//! Nothing is ever run again here. A statement that was already sent may have
//! been applied, so whether to repeat it is the user's decision.

use futures_util::future::{BoxFuture, FutureExt};
use serde::Serialize;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tauri::Emitter;
use tokio::time::{sleep, Instant};

use super::backend::{EngineError, PinnedSession};
use super::error::PyroError;
use super::models::{QueryExecutionResult, ScriptExecutionResult};
use super::safe_mode::{tokenize_sql, Token};
use super::ssh::{SshTunnel, TunnelCore, TunnelState};
use super::state::is_write;

const STATE_EVENT: &str = "ssh-tunnel-state";
const LOST_TRANSACTIONS_EVENT: &str = "manual-tx-lost";
/// `EngineError::code` of an operation interrupted by the tunnel.
const INTERRUPTED_CODE: &str = "PYRO_SSH_TUNNEL";
/// How long a new statement waits for a tunnel that is being reopened.
const REOPEN_PATIENCE: Duration = Duration::from_secs(10);
/// The connection can fail an instant before `ssh` finishes exiting.
const EXIT_GRACE: Duration = Duration::from_millis(100);

static APP: OnceLock<tauri::AppHandle> = OnceLock::new();

/// Called once at startup; without it (unit tests) nothing is emitted.
pub fn init(app: tauri::AppHandle) {
    let _ = APP.set(app);
}

#[derive(Clone, Serialize)]
struct StateEvent {
    state: &'static str,
    reason: Option<String>,
}

pub fn announce(state: &TunnelState) {
    let Some(app) = APP.get() else { return };
    let (state, reason) = match state {
        TunnelState::Up => ("up", None),
        TunnelState::Reconnecting => ("reconnecting", None),
        TunnelState::Failed(reason) => ("failed", Some(reason.clone())),
    };
    let _ = app.emit(STATE_EVENT, StateEvent { state, reason });
}

/// Manual transaction of an editor tab that ended with the tunnel.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct LostTransaction {
    pub tab_id: String,
    pub pending_statements: u32,
    /// It was being committed: the changes may have been saved.
    pub in_doubt: bool,
}

pub fn announce_lost_transactions(lost: Vec<LostTransaction>) {
    if let (false, Some(app)) = (lost.is_empty(), APP.get()) {
        let _ = app.emit(LOST_TRANSACTIONS_EVENT, lost);
    }
}

/// What was running when the tunnel went down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Interrupted {
    Read,
    /// Autocommit write, or a transaction sent as a whole: maybe applied.
    Write,
    /// Statement of an open transaction: undone by the server.
    InTransaction,
    /// COMMIT, or a statement that commits by itself: maybe applied.
    Commit,
}

impl Interrupted {
    pub fn of(sql: &str) -> Self {
        if is_write(sql) {
            Self::Write
        } else {
            Self::Read
        }
    }

    pub fn in_transaction(sql: &str) -> Self {
        if may_commit(sql) {
            Self::Commit
        } else {
            Self::InTransaction
        }
    }

    fn message(self) -> String {
        match self {
            Self::Read => crate::tr!("db.ssh.cutRead"),
            Self::Write => crate::tr!("db.ssh.cutWrite"),
            Self::InTransaction => crate::tr!("db.ssh.cutTransaction"),
            Self::Commit => crate::tr!("db.ssh.cutCommit"),
        }
        .to_string()
    }

    pub fn error(self) -> PyroError {
        PyroError::Connection(self.message())
    }
}

/// Whether `sql` could have ended the transaction by saving it. Only plain
/// data statements are known not to: DDL commits implicitly in some engines
/// and a procedure can commit inside.
pub fn may_commit(sql: &str) -> bool {
    const DATA_STATEMENTS: [&str; 16] = [
        "SELECT",
        "INSERT",
        "UPDATE",
        "DELETE",
        "REPLACE",
        "MERGE",
        "WITH",
        "VALUES",
        "TABLE",
        "SHOW",
        "DESCRIBE",
        "DESC",
        "EXPLAIN",
        "SAVEPOINT",
        "ROLLBACK",
        "USE",
    ];
    tokenize_sql(sql)
        .split(|token| matches!(token, Token::Semicolon))
        .filter_map(|statement| {
            statement.iter().find_map(|token| match token {
                Token::Word(word) => Some(word.to_ascii_uppercase()),
                _ => None,
            })
        })
        .any(|first| !DATA_STATEMENTS.contains(&first.as_str()))
}

/// A stretch of the tunnel during which something was opened or started.
#[derive(Clone)]
pub struct TunnelMark {
    core: Arc<TunnelCore>,
    stretch: u64,
}

impl TunnelMark {
    pub fn is_cut(&self) -> bool {
        self.core.cut_since(self.stretch)
    }

    pub fn belongs_to(&self, core: &Arc<TunnelCore>) -> bool {
        Arc::ptr_eq(&self.core, core)
    }

    /// After a failure: whether the tunnel explains it.
    async fn explains_failure(&self) -> bool {
        let deadline = Instant::now() + EXIT_GRACE;
        while !self.is_cut() {
            if Instant::now() >= deadline {
                return false;
            }
            sleep(Duration::from_millis(20)).await;
        }
        true
    }
}

/// Waits for the tunnel (if there is one) to be up. On error nothing was sent.
pub async fn ready(tunnel: Option<&SshTunnel>) -> Result<Option<TunnelMark>, PyroError> {
    let Some(tunnel) = tunnel else {
        return Ok(None);
    };
    let core = tunnel.core();
    let deadline = Instant::now() + REOPEN_PATIENCE;
    loop {
        let stretch = core.stretch();
        if core.is_closed() {
            return Err(PyroError::NotConnected);
        }
        match core.state() {
            TunnelState::Up => {
                return Ok(Some(TunnelMark {
                    core: core.clone(),
                    stretch,
                }))
            }
            TunnelState::Failed(reason) => {
                return Err(PyroError::Connection(crate::tr!(
                    "db.ssh.notReopened",
                    reason = reason
                )))
            }
            TunnelState::Reconnecting if Instant::now() >= deadline => {
                return Err(PyroError::Connection(crate::tr!("db.ssh.stillDown").into()))
            }
            TunnelState::Reconnecting => sleep(Duration::from_millis(100)).await,
        }
    }
}

/// Error of an operation, which can be replaced when the tunnel explains it.
pub trait TunnelError: From<PyroError> + Send {
    fn interrupted(what: Interrupted) -> Self;
}

impl TunnelError for PyroError {
    fn interrupted(what: Interrupted) -> Self {
        what.error()
    }
}

impl TunnelError for EngineError {
    fn interrupted(what: Interrupted) -> Self {
        Self {
            code: Some(INTERRUPTED_CODE.into()),
            ..Self::new(what.error().to_string())
        }
    }
}

/// Whether the tunnel interrupted the operation, so it must not be repeated
/// (in smaller batches, for example) and the next ones make no sense.
pub fn was_interrupted(error: &EngineError) -> bool {
    error.code.as_deref() == Some(INTERRUPTED_CODE)
}

/// Runs `operation` once the tunnel is up, and explains a failure caused by it.
pub async fn guarded<T, E: TunnelError>(
    tunnel: Option<&SshTunnel>,
    what: Interrupted,
    operation: BoxFuture<'_, Result<T, E>>,
) -> Result<T, E> {
    let mark = ready(tunnel).await.map_err(E::from)?;
    explained(mark.as_ref(), what, operation).await
}

/// Same as [`guarded`] for work on a connection opened during `mark`.
pub async fn explained<T, E: TunnelError>(
    mark: Option<&TunnelMark>,
    what: Interrupted,
    operation: BoxFuture<'_, Result<T, E>>,
) -> Result<T, E> {
    let result = operation.await;
    if let (Err(_), Some(mark)) = (&result, mark) {
        if mark.explains_failure().await {
            return Err(E::interrupted(what));
        }
    }
    result
}

/// Same as [`guarded`] for a script, whose failure comes inside the result.
pub async fn guarded_script(
    tunnel: Option<&SshTunnel>,
    has_writes: bool,
    operation: BoxFuture<'_, Result<ScriptExecutionResult, PyroError>>,
) -> Result<ScriptExecutionResult, PyroError> {
    let mark = ready(tunnel).await?;
    let what = if has_writes {
        Interrupted::Write
    } else {
        Interrupted::Read
    };
    let mut script = explained(mark.as_ref(), what, operation).await?;
    if let (false, Some(mark)) = (script.success, mark) {
        if mark.explains_failure().await {
            explain_script(&mut script);
        }
    }
    Ok(script)
}

fn explain_script(script: &mut ScriptExecutionResult) {
    let failed = script
        .failed_statement_index
        .and_then(|index| {
            script
                .statements
                .iter_mut()
                .find(|statement| statement.statement_index == index)
        })
        .filter(|statement| statement.error.is_some());
    let Some(statement) = failed else { return };
    let error = Interrupted::of(&statement.sql).error().to_string();
    statement.message = format!("Error: {error}");
    statement.error = Some(error.clone());
    script.error = Some(error);
}

/// Reserved connection that explains the failures caused by the tunnel.
pub struct TunneledSession {
    inner: Box<dyn PinnedSession>,
    mark: TunnelMark,
    /// Runs with autocommit off.
    in_transaction: bool,
}

/// Reserves a connection with `open` once the tunnel is up.
pub async fn reserve(
    tunnel: Option<&SshTunnel>,
    in_transaction: bool,
    open: BoxFuture<'_, Result<Box<dyn PinnedSession>, PyroError>>,
) -> Result<Box<dyn PinnedSession>, PyroError> {
    let mark = ready(tunnel).await?;
    let inner = explained(mark.as_ref(), Interrupted::Read, open).await?;
    Ok(match mark {
        Some(mark) => Box::new(TunneledSession {
            inner,
            mark,
            in_transaction,
        }),
        None => inner,
    })
}

impl PinnedSession for TunneledSession {
    fn query<'a>(
        &'a mut self,
        sql: &'a str,
        database: Option<&'a str>,
    ) -> BoxFuture<'a, Result<QueryExecutionResult, PyroError>> {
        let what = if self.in_transaction {
            Interrupted::in_transaction(sql)
        } else {
            Interrupted::of(sql)
        };
        async move {
            // Some drivers reconnect by themselves; this statement would then
            // run without the ones before it.
            if self.in_transaction && self.mark.is_cut() {
                return Err(Interrupted::InTransaction.error());
            }
            explained(Some(&self.mark), what, self.inner.query(sql, database)).await
        }
        .boxed()
    }

    fn tunnel_mark(&self) -> Option<&TunnelMark> {
        Some(&self.mark)
    }

    fn release(self: Box<Self>) -> BoxFuture<'static, ()> {
        // Cleaning up a dead connection would only wait for its timeout.
        if self.mark.is_cut() {
            return async move { drop(self.inner) }.boxed();
        }
        self.inner.release()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_data_statements_are_known_not_to_commit() {
        assert!(!may_commit(
            "UPDATE t SET a = 1; /* COMMIT */ SELECT 'commit'"
        ));
        assert!(!may_commit("ROLLBACK"));
        for sql in [
            "commit",
            "SELECT 1; COMMIT",
            "CREATE TABLE t (a INT)",
            "CALL p()",
        ] {
            assert!(may_commit(sql), "{sql}");
        }
    }

    #[test]
    fn a_write_is_reported_as_maybe_applied_and_a_read_is_not() {
        let write = Interrupted::of("DELETE FROM t").error().to_string();
        let read = Interrupted::of("SELECT 1").error().to_string();
        assert_ne!(write, read);
        assert!(was_interrupted(&EngineError::interrupted(
            Interrupted::Write
        )));
        assert!(!was_interrupted(&EngineError::new("duplicate key")));
    }
}
