//! Stopping a statement. DuckDB forgets an interruption that arrives before the
//! statement starts, so it is repeated until the work ends.

use ::duckdb::{Connection, InterruptHandle};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

const REPEAT: Duration = Duration::from_millis(25);

enum State {
    /// Waiting for a connection.
    Waiting {
        cancelled: bool,
    },
    Running(Arc<InterruptHandle>),
    Finished,
}

type Entry = Arc<Mutex<State>>;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What is running, by the id the interface gave it.
#[derive(Default, Clone)]
pub struct Running(Arc<Mutex<HashMap<String, Entry>>>);

/// One statement in `Running`, until it is dropped.
pub struct RunningQuery {
    running: Running,
    id: String,
    state: Entry,
}

impl Running {
    pub fn register(&self, id: &str) -> RunningQuery {
        let state = Arc::new(Mutex::new(State::Waiting { cancelled: false }));
        lock(&self.0).insert(id.to_string(), Arc::clone(&state));
        RunningQuery {
            running: self.clone(),
            id: id.to_string(),
            state,
        }
    }

    /// Whether there was something to stop.
    pub fn cancel(&self, id: &str) -> bool {
        let entry = lock(&self.0).get(id).cloned();
        entry.map(stop).is_some()
    }

    pub fn cancel_all(&self) {
        let entries: Vec<Entry> = lock(&self.0).values().cloned().collect();
        entries.into_iter().for_each(stop);
    }
}

fn stop(entry: Entry) {
    if !interrupt(&entry) {
        return;
    }
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(REPEAT).await;
            if !interrupt(&entry) {
                break;
            }
        }
    });
}

/// Interrupts once; false when repeating it makes no sense. The lock is held so that
/// it never reaches whoever uses the connection next.
fn interrupt(entry: &Entry) -> bool {
    match &mut *lock(entry) {
        State::Waiting { cancelled } => {
            *cancelled = true;
            false
        }
        State::Running(handle) => {
            handle.interrupt();
            true
        }
        State::Finished => false,
    }
}

impl RunningQuery {
    /// The statement is about to run on `conn`; false if it was cancelled before.
    pub fn start(&self, conn: &Connection) -> bool {
        let mut state = lock(&self.state);
        if matches!(*state, State::Waiting { cancelled: true }) {
            return false;
        }
        *state = State::Running(conn.interrupt_handle());
        true
    }
}

impl Drop for RunningQuery {
    fn drop(&mut self) {
        *lock(&self.state) = State::Finished;
        let mut running = lock(&self.running.0);
        if running
            .get(&self.id)
            .is_some_and(|entry| Arc::ptr_eq(entry, &self.state))
        {
            running.remove(&self.id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SLOW: &str = "SELECT sum(a.range * b.range) FROM range(3000000) a, range(3000) b";

    #[tokio::test]
    async fn a_cancellation_before_the_statement_is_not_lost() {
        let conn = Connection::open_in_memory().unwrap();
        let running = Running::default();

        let query = running.register("q");
        assert!(running.cancel("q"));
        assert!(!query.start(&conn), "cancelled while it waited");
        drop(query);
        assert!(!running.cancel("q"));

        // Cancelled with the connection ready and the statement not sent yet.
        let query = running.register("q");
        assert!(query.start(&conn));
        assert!(running.cancel("q"));
        let conn = tokio::task::spawn_blocking(move || {
            std::thread::sleep(Duration::from_millis(5));
            assert!(conn.execute_batch(SLOW).is_err());
            drop(query);
            conn
        })
        .await
        .unwrap();

        // And it does not reach the next statement of the connection.
        tokio::time::sleep(REPEAT * 2).await;
        conn.execute_batch("SELECT 1").unwrap();
    }
}
