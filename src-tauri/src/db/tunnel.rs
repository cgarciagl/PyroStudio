use base64::Engine;
use serde::Serialize;
use serde_json::Value;
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::Semaphore;

use super::engine::DbEngine;
use super::error::PyroError;
use super::restore::split_sql_statements_for_engine;
use super::safe_mode::tokenize_sql;
use super::script_progress;
use crate::db::models::{
    ConnectionConfig, HttpTunnelConfig, QueryExecutionResult, ScriptExecutionResult,
    ScriptStatementResult, ServerInfo,
};

const PYRO_TUNNEL_MAGIC: u32 = 0x5059_524F; // "PYRO"
const PYRO_TUNNEL_VERSION: u16 = 1;
const DEFAULT_TIMEOUT_SECONDS: u64 = 30;
const MAX_TIMEOUT_SECONDS: u64 = 120;
const DEFAULT_MAX_RESPONSE_BYTES: usize = 32 * 1024 * 1024;
const HARD_MAX_RESPONSE_BYTES: usize = 64 * 1024 * 1024;
const MAX_REQUEST_BYTES: usize = 8 * 1024 * 1024;
const MAX_TUNNEL_FIELDS: usize = 4096;
const MAX_TUNNEL_ROWS: usize = 20_000;
const DB_TLS_HEADER: &str = "x-pyro-db-tls";
const CAPS_HEADER: &str = "x-pyro-tunnel-caps";
/// The tunnel stops a batch at its first failing query (older scripts run them all).
const CAP_STOP_ON_ERROR: &str = "stop-on-error";
/// The tunnel can flush each result of a batch as soon as its query finishes
/// (`stream=1`), so the time limit applies per statement.
const CAP_STREAM: &str = "stream";
/// Mirrors PYRO_MAX_QUERIES_PER_BATCH in pyro_tunnel.php.
pub(crate) const MAX_SCRIPT_STATEMENTS: usize = 100;
fn plaintext_db_hop_warning() -> String {
    crate::tr!("db.tunnel.__1")
}
static REQUEST_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug)]
pub struct TunnelClient {
    client: reqwest::Client,
    request_slots: Arc<Semaphore>,
    /// Last `X-Pyro-Tunnel-Caps` seen: whether multi-statement scripts may be
    /// sent as a query list. Shared by clones of the client.
    stop_on_error: Arc<AtomicBool>,
    /// Last caps also announced `stream`.
    stream_results: Arc<AtomicBool>,
    /// For streamed scripts: no total limit, only between received bytes, so
    /// the configured timeout counts per statement.
    stream_client: reqwest::Client,
    timeout: Duration,
    pub config: ConnectionConfig,
    pub tunnel: HttpTunnelConfig,
}

impl TunnelClient {
    pub fn new(config: ConnectionConfig, tunnel: HttpTunnelConfig) -> Result<Self, PyroError> {
        validate_endpoint(&tunnel.url)?;
        let timeout = tunnel
            .timeout_seconds
            .unwrap_or(DEFAULT_TIMEOUT_SECONDS)
            .clamp(1, MAX_TIMEOUT_SECONDS);
        let timeout = Duration::from_secs(timeout);
        let builder = || {
            reqwest::Client::builder()
                .connect_timeout(timeout)
                .tcp_nodelay(true)
                .pool_max_idle_per_host(8)
                .pool_idle_timeout(Duration::from_secs(90))
                .user_agent(concat!("PyroStudio/", env!("CARGO_PKG_VERSION")))
        };
        let build_error = |_| PyroError::Tunnel(crate::tr!("db.tunnel.__2").into());
        let client = builder().timeout(timeout).build().map_err(build_error)?;
        let stream_client = builder()
            .read_timeout(timeout)
            .build()
            .map_err(build_error)?;
        Ok(Self {
            client,
            request_slots: Arc::new(Semaphore::new(6)),
            stop_on_error: Arc::new(AtomicBool::new(false)),
            stream_results: Arc::new(AtomicBool::new(false)),
            stream_client,
            timeout,
            config,
            tunnel,
        })
    }

    pub async fn test_connection(&self) -> Result<ServerInfo, PyroError> {
        let start = Instant::now();
        let form = vec![
            ("actn", "C".to_string()),
            ("host", self.config.host.clone()),
            ("port", self.port_field()),
            ("login", self.config.user.clone()),
            ("password", self.config.password.clone().unwrap_or_default()),
        ]
        .into_iter()
        .map(|(key, value)| (key.to_string(), value))
        .chain(self.database_fields(None))
        .collect::<Vec<_>>();
        let response = self.send_form_with_meta(&form, None).await?;
        let elapsed = start.elapsed().as_millis() as u64;

        let (server_info_str, host_info) =
            parse_connect_response_for(&response.body, self.config.engine)?;

        // The tunnel reports a plain-text hop only for remote targets; the
        // client checks the host too so a loopback target never warns.
        let mut warnings = Vec::new();
        if response.db_tls_off && !is_loopback_host(&self.config.host) {
            warnings.push(plaintext_db_hop_warning());
        }

        let (current_user, current_database) = match self.sqlite_file() {
            Some(file) => (
                crate::db::sqlite::connect::file_name(&file),
                Some("main".to_string()),
            ),
            None if self.config.engine == DbEngine::Postgres => {
                // PyroStudio's "database" is the schema, as on direct connections.
                let (user, schema) = self.postgres_session_names().await?;
                (format!("{user} ({host_info})"), schema)
            }
            None if self.config.engine == DbEngine::Oracle => {
                let (user, schema) = self.oracle_session_names().await?;
                (format!("{user} ({host_info})"), schema)
            }
            None if self.config.engine == DbEngine::Firebird => {
                let (user, database) = self.firebird_session_names().await?;
                (format!("{user} ({host_info})"), database)
            }
            None if self.config.engine == DbEngine::SqlServer => {
                let (user, database) = self.sqlserver_session_names().await?;
                (format!("{user} ({host_info})"), database)
            }
            None => (
                format!("{} ({})", self.config.user, host_info),
                self.config.database.clone(),
            ),
        };
        Ok(ServerInfo {
            version: server_info_str,
            current_user,
            current_database,
            ping_ms: elapsed,
            warnings,
        })
    }

    /// Current role and schema of a PostgreSQL tunnel session.
    async fn postgres_session_names(&self) -> Result<(String, Option<String>), PyroError> {
        let result = self
            .execute_query("SELECT current_user::text, current_schema()::text", None)
            .await?;
        let cell = |index: usize| {
            result
                .rows
                .first()
                .and_then(|row| row.get(index))
                .and_then(Value::as_str)
                .map(str::to_string)
        };
        Ok((cell(0).unwrap_or_else(|| self.config.user.clone()), cell(1)))
    }

    /// Current user and schema of an Oracle tunnel session.
    async fn oracle_session_names(&self) -> Result<(String, Option<String>), PyroError> {
        let result = self
            .execute_query(
                "SELECT SYS_CONTEXT('USERENV', 'SESSION_USER'), \
                 SYS_CONTEXT('USERENV', 'CURRENT_SCHEMA') FROM dual",
                None,
            )
            .await?;
        let cell = |index: usize| {
            result
                .rows
                .first()
                .and_then(|row| row.get(index))
                .and_then(Value::as_str)
                .map(str::to_string)
        };
        Ok((cell(0).unwrap_or_else(|| self.config.user.clone()), cell(1)))
    }

    fn decode_context(&self) -> DecodeContext {
        DecodeContext {
            engine: self.config.engine,
            legacy_encoding: crate::db::firebird::row::resolve_legacy_encoding(
                self.config.legacy_charset.as_deref(),
            ),
        }
    }

    /// Current user and database name of a Firebird tunnel session.
    async fn firebird_session_names(&self) -> Result<(String, Option<String>), PyroError> {
        let result = self
            .execute_query(
                "SELECT TRIM(CURRENT_USER), TRIM(MON$DATABASE_NAME) FROM MON$DATABASE",
                None,
            )
            .await?;
        let cell = |index: usize| {
            result
                .rows
                .first()
                .and_then(|row| row.get(index))
                .and_then(Value::as_str)
                .map(str::to_string)
        };
        Ok((
            cell(0).unwrap_or_else(|| self.config.user.clone()),
            cell(1).map(|path| crate::db::firebird::connect::display_database_name(&path)),
        ))
    }

    /// Login and current database of a SQL Server tunnel session.
    async fn sqlserver_session_names(&self) -> Result<(String, Option<String>), PyroError> {
        let result = self
            .execute_query("SELECT SUSER_SNAME(), DB_NAME()", None)
            .await?;
        let cell = |index: usize| {
            result
                .rows
                .first()
                .and_then(|row| row.get(index))
                .and_then(Value::as_str)
                .map(str::to_string)
        };
        Ok((cell(0).unwrap_or_else(|| self.config.user.clone()), cell(1)))
    }

    /// Port sent to the tunnel; PostgreSQL defaults to 5432, Oracle to 1521,
    /// Firebird to 3050 and SQL Server to 1433.
    fn port_field(&self) -> String {
        if self.config.port == 0 {
            if self.config.engine == DbEngine::Firebird {
                return crate::db::firebird::connect::DEFAULT_PORT.to_string();
            }
            if self.config.engine == DbEngine::Postgres {
                return crate::db::postgres::connect::DEFAULT_PORT.to_string();
            }
            if self.config.engine == DbEngine::Oracle {
                return crate::db::oracle::connect::DEFAULT_PORT.to_string();
            }
            if self.config.engine == DbEngine::SqlServer {
                return crate::db::sqlserver::connect::DEFAULT_PORT.to_string();
            }
        }
        self.config.port.to_string()
    }

    /// Remote database file of a SQLite tunnel.
    fn sqlite_file(&self) -> Option<String> {
        if self.config.engine != DbEngine::Sqlite {
            return None;
        }
        self.config.file_path.clone()
    }

    /// Fields that select the database: the schema (`db`) and, for SQLite,
    /// the file on the server (`dbfile`, which the SQLite tunnel reads first).
    /// PostgreSQL and Oracle connect to the profile's database/service (`db`)
    /// and pass the active schema in `schema`. On every engine, read-only
    /// sessions also send `readOnly=1` so the server rejects writes.
    fn database_fields(&self, database: Option<&str>) -> Vec<(String, String)> {
        if self.config.engine == DbEngine::Postgres {
            let mut fields = vec![
                (
                    "db".to_string(),
                    crate::db::postgres::connect::database_name(&self.config).to_string(),
                ),
                (
                    "schema".to_string(),
                    database.map(str::trim).unwrap_or_default().to_string(),
                ),
            ];
            if self.config.read_only {
                fields.push(("readOnly".to_string(), "1".to_string()));
            }
            return fields;
        }
        if self.config.engine == DbEngine::Oracle {
            let mut fields = vec![
                (
                    "db".to_string(),
                    crate::db::oracle::connect::service_name(&self.config).to_string(),
                ),
                (
                    "schema".to_string(),
                    database.map(str::trim).unwrap_or_default().to_string(),
                ),
            ];
            if self.config.read_only {
                fields.push(("readOnly".to_string(), "1".to_string()));
            }
            return fields;
        }
        if self.config.engine == DbEngine::Firebird {
            // One database per connection: the profile's path or alias, never
            // the tree's display name.
            let path = self
                .config
                .database
                .as_deref()
                .or(self.config.file_path.as_deref())
                .unwrap_or_default()
                .trim()
                .to_string();
            let mut fields = vec![("db".to_string(), path)];
            if let Some(role) = self.config.role.as_deref().map(str::trim) {
                if !role.is_empty() {
                    fields.push(("role".to_string(), role.to_string()));
                }
            }
            if self.config.read_only {
                fields.push(("readOnly".to_string(), "1".to_string()));
            }
            return fields;
        }
        if self.config.engine == DbEngine::SqlServer {
            // One database per connection: the profile's (empty = the login's
            // default). The tree's "database" is a schema there, and the SQL
            // already qualifies it, as on direct connections.
            let database = self
                .config
                .database
                .as_deref()
                .map(str::trim)
                .unwrap_or_default()
                .to_string();
            let mut fields = vec![("db".to_string(), database)];
            if self.config.read_only {
                fields.push(("readOnly".to_string(), "1".to_string()));
            }
            return fields;
        }
        let schema = database
            .map(str::to_string)
            .or_else(|| self.config.database.clone())
            .unwrap_or_default();
        let mut fields = vec![("db".to_string(), schema)];
        if let Some(file) = self.sqlite_file() {
            fields.push(("dbfile".to_string(), file));
        }
        if self.config.read_only {
            fields.push(("readOnly".to_string(), "1".to_string()));
        }
        fields
    }

    pub async fn execute_query(
        &self,
        sql: &str,
        database: Option<&str>,
    ) -> Result<QueryExecutionResult, PyroError> {
        self.execute_query_cancellable(sql, database, None).await
    }

    pub async fn execute_query_cancellable(
        &self,
        sql: &str,
        database: Option<&str>,
        query_id: Option<&str>,
    ) -> Result<QueryExecutionResult, PyroError> {
        // Without the capability the script goes as one query: the server
        // rejects it whole (multi-statements are off), so nothing runs. An
        // older tunnel would keep running a list after a failure.
        if self.stop_on_error.load(Ordering::Relaxed) {
            let statements = split_script(sql, self.config.engine);
            if statements.len() > 1 {
                return self.execute_script(&statements, database, query_id).await;
            }
        }
        let sql_tagged = tag_query(sql, query_id);
        let results = self.execute_queries(&[&sql_tagged], database).await?;
        results
            .into_iter()
            .next()
            .ok_or_else(|| PyroError::Tunnel(crate::tr!("db.tunnel.__3")))
    }

    /// Runs a multi-statement editor script in one request (one DB session),
    /// keeping the first result set when a later statement fails.
    async fn execute_script(
        &self,
        statements: &[String],
        database: Option<&str>,
        query_id: Option<&str>,
    ) -> Result<QueryExecutionResult, PyroError> {
        if statements.len() > MAX_SCRIPT_STATEMENTS {
            return Err(PyroError::Tunnel(crate::tr!(
                "db.tunnel.__4",
                max_script_statements = MAX_SCRIPT_STATEMENTS,
                statements_len = statements.len()
            )));
        }
        let tagged: Vec<String> = statements
            .iter()
            .map(|stmt| tag_query(stmt, query_id))
            .collect();
        let queries: Vec<&str> = tagged.iter().map(String::as_str).collect();
        let (bytes, elapsed) = self.send_queries(&queries, database).await?;
        let (results, failure) = parse_query_batch(&bytes, elapsed, self.decode_context())?;
        merge_script_results(results, failure, elapsed)
    }

    pub async fn execute_script_batch(
        &self,
        statements: &[String],
        database: Option<&str>,
        query_id: Option<&str>,
        stop_on_error: bool,
    ) -> Result<ScriptExecutionResult, PyroError> {
        let start = Instant::now();
        if statements.len() > MAX_SCRIPT_STATEMENTS {
            return Err(PyroError::Tunnel(crate::tr!(
                "db.tunnel.__4",
                max_script_statements = MAX_SCRIPT_STATEMENTS,
                statements_len = statements.len()
            )));
        }
        let tagged: Vec<String> = statements
            .iter()
            .map(|stmt| tag_query(stmt, query_id))
            .collect();
        let queries: Vec<&str> = tagged.iter().map(String::as_str).collect();
        if self.stream_results.load(Ordering::Relaxed) {
            return self
                .execute_script_streamed(
                    statements,
                    &queries,
                    database,
                    query_id,
                    stop_on_error,
                    start,
                )
                .await;
        }
        let mut form = self.query_form(&queries, database);
        push_continue_on_error(&mut form, stop_on_error);
        check_request_size(&form)?;
        let bytes = self.send_form(&form).await?;
        let elapsed = start.elapsed().as_millis() as u64;
        let outcomes = parse_query_outcomes(&bytes, elapsed, self.decode_context())?;
        Ok(script_result(statements, outcomes, None, start))
    }

    /// Streamed script: the tunnel flushes each result as its statement ends.
    /// Progress is reported per statement and the timeout counts per statement;
    /// when it fires, the finished statements are kept and the running one is
    /// cancelled on the server.
    async fn execute_script_streamed(
        &self,
        statements: &[String],
        queries: &[&str],
        database: Option<&str>,
        query_id: Option<&str>,
        stop_on_error: bool,
        start: Instant,
    ) -> Result<ScriptExecutionResult, PyroError> {
        let total = statements.len();
        let mut form = self.query_form(queries, database);
        form.push(("stream".to_string(), "1".to_string()));
        push_continue_on_error(&mut form, stop_on_error);
        check_request_size(&form)?;

        script_progress::report(query_id, 0, total, 0);
        let mut scanner = BatchScanner::default();
        let response = {
            let mut on_body = |body: &[u8]| {
                let elapsed = start.elapsed().as_millis() as u64;
                if scanner.advance(body, elapsed) {
                    script_progress::report(query_id, scanner.completed(), total, elapsed);
                }
            };
            self.send_form_with_meta(&form, Some(&mut on_body)).await?
        };
        let elapsed = start.elapsed().as_millis() as u64;

        let Some(interruption) = response.interrupted else {
            let outcomes = parse_query_outcomes(&response.body, elapsed, self.decode_context())?;
            return Ok(script_result(
                statements,
                outcomes,
                Some(scanner.durations()),
                start,
            ));
        };

        if !scanner.header_seen() {
            return Err(interruption.into_error());
        }
        if interruption.timed_out {
            if let Some(query_id) = query_id {
                let _ = self.cancel_query(query_id).await;
            }
        }
        let complete = &response.body[..scanner.complete_len()];
        let mut outcomes = parse_query_outcomes(complete, elapsed, self.decode_context())?;
        // In stop-on-error mode the server stopped at the failing statement itself.
        if stop_on_error && outcomes.iter().any(Result::is_err) {
            return Ok(script_result(
                statements,
                outcomes,
                Some(scanner.durations()),
                start,
            ));
        }
        let done = outcomes.len();
        let message = if interruption.timed_out {
            crate::tr!(
                "db.tunnel.__5",
                v0 = done + 1,
                total = total,
                v1 = self.timeout.as_secs(),
                done = done
            )
        } else {
            crate::tr!("db.tunnel.__6", v0 = done + 1, total = total, done = done)
        };
        outcomes.push(Err(QueryFailure { errno: 0, message }));
        Ok(script_result(
            statements,
            outcomes,
            Some(scanner.durations()),
            start,
        ))
    }
}

/// Asks the tunnel to keep running after a failing statement (#37). Tunnels older
/// than this field ignore it and stop at the first error, as before.
fn push_continue_on_error(form: &mut Vec<(String, String)>, stop_on_error: bool) {
    if !stop_on_error {
        form.push(("continueOnError".to_string(), "1".to_string()));
    }
}

/// Builds the editor result of a tunnel script: one entry per statement the
/// tunnel answered (successful or failed). `durations` holds each statement's own
/// time when the response was streamed. The first failure is the script's error.
fn script_result(
    statements: &[String],
    outcomes: Vec<Result<QueryExecutionResult, QueryFailure>>,
    durations: Option<&[u64]>,
    start: Instant,
) -> ScriptExecutionResult {
    let mut stmt_results = Vec::with_capacity(statements.len());
    let mut failed_idx = None;
    let mut overall_error = None;
    for (idx, outcome) in outcomes.into_iter().enumerate() {
        let sql = statements.get(idx).cloned().unwrap_or_default();
        match outcome {
            Ok(mut qr) => {
                if let Some(ms) = durations.and_then(|d| d.get(idx)) {
                    qr.execution_time_ms = *ms;
                }
                stmt_results.push(ScriptStatementResult::from_query_result(idx, sql, qr));
            }
            Err(f) => {
                let err_msg = f.describe();
                stmt_results.push(ScriptStatementResult {
                    statement_index: idx,
                    sql,
                    columns: vec![],
                    rows: vec![],
                    affected_rows: 0,
                    execution_time_ms: 0,
                    message: format!("Error: {err_msg}"),
                    warning: None,
                    is_result_set: false,
                    error: Some(err_msg.clone()),
                });
                if failed_idx.is_none() {
                    failed_idx = Some(idx);
                    overall_error = Some(err_msg);
                }
            }
        }
    }

    let total_time_ms = start.elapsed().as_millis() as u64;
    let success = overall_error.is_none();
    ScriptExecutionResult {
        statements: stmt_results,
        total_time_ms,
        success,
        error: overall_error,
        failed_statement_index: failed_idx,
    }
}

impl TunnelClient {
    pub async fn cancel_query(&self, query_id: &str) -> Result<bool, PyroError> {
        if self.config.engine == DbEngine::Sqlite {
            return Ok(false);
        }
        let mut form = vec![
            ("actn".to_string(), "K".to_string()),
            ("host".to_string(), self.config.host.clone()),
            ("port".to_string(), self.port_field()),
            ("login".to_string(), self.config.user.clone()),
            (
                "password".to_string(),
                self.config.password.clone().unwrap_or_default(),
            ),
            ("qid".to_string(), query_id.to_string()),
        ];
        if matches!(
            self.config.engine,
            DbEngine::Postgres | DbEngine::Oracle | DbEngine::Firebird | DbEngine::SqlServer
        ) {
            form.extend(self.database_fields(None));
        }

        let bytes = self.send_form(&form).await?;
        let mut offset = 0;
        parse_header(&bytes, &mut offset, self.config.engine)?;
        let msg = read_string_block(&bytes, &mut offset).unwrap_or_default();
        Ok(msg.contains("successfully"))
    }

    pub async fn execute_queries(
        &self,
        queries: &[&str],
        database: Option<&str>,
    ) -> Result<Vec<QueryExecutionResult>, PyroError> {
        let (bytes, elapsed) = self.send_queries(queries, database).await?;
        parse_query_response(&bytes, elapsed, self.decode_context())
    }

    /// Sends a query batch and returns the raw response plus elapsed ms.
    async fn send_queries(
        &self,
        queries: &[&str],
        database: Option<&str>,
    ) -> Result<(Vec<u8>, u64), PyroError> {
        let start = Instant::now();
        let form = self.query_form(queries, database);
        check_request_size(&form)?;
        let bytes = self.send_form(&form).await?;
        Ok((bytes, start.elapsed().as_millis() as u64))
    }

    fn query_form(&self, queries: &[&str], database: Option<&str>) -> Vec<(String, String)> {
        let encode_base64 = self.tunnel.encode_base64.unwrap_or(true);

        let mut form: Vec<(String, String)> = vec![
            ("actn".to_string(), "Q".to_string()),
            ("host".to_string(), self.config.host.clone()),
            ("port".to_string(), self.port_field()),
            ("login".to_string(), self.config.user.clone()),
            (
                "password".to_string(),
                self.config.password.clone().unwrap_or_default(),
            ),
        ];

        form.extend(self.database_fields(database));

        if encode_base64 {
            form.push(("encodeBase64".to_string(), "1".to_string()));
            for q in queries {
                let b64 = base64::engine::general_purpose::STANDARD.encode(q.as_bytes());
                form.push(("q[]".to_string(), b64));
            }
        } else {
            form.push(("encodeBase64".to_string(), "0".to_string()));
            for q in queries {
                form.push(("q[]".to_string(), q.to_string()));
            }
        }

        form
    }

    async fn send_form<T: Serialize + ?Sized>(&self, form: &T) -> Result<Vec<u8>, PyroError> {
        Ok(self.send_form_with_meta(form, None).await?.body)
    }

    /// With `on_body` the response is streamed: the callback sees the body
    /// received so far after each chunk, and a timeout or broken connection
    /// mid-body returns what arrived (`interrupted`) instead of an error.
    async fn send_form_with_meta<T: Serialize + ?Sized>(
        &self,
        form: &T,
        mut on_body: Option<&mut BodyObserver<'_>>,
    ) -> Result<TunnelResponse, PyroError> {
        let estimated_body_size = serde_json::to_vec(form)
            .map_err(|_| PyroError::Tunnel(crate::tr!("db.tunnel.__7").into()))?
            .len()
            .saturating_mul(3);
        if estimated_body_size > MAX_REQUEST_BYTES {
            return Err(PyroError::Tunnel(crate::tr!("db.tunnel.__8").into()));
        }
        let _request_slot = self
            .request_slots
            .acquire()
            .await
            .map_err(|_| PyroError::Tunnel(crate::tr!("db.tunnel.__9").into()))?;
        let request_id = next_request_id();
        let client = if on_body.is_some() {
            &self.stream_client
        } else {
            &self.client
        };
        let mut request = client
            .post(&self.tunnel.url)
            .header("X-Request-Id", &request_id)
            .form(form);
        if let Some(token) = self
            .tunnel
            .auth_token
            .as_deref()
            .filter(|token| !token.is_empty())
        {
            // X-Pyro-Token survives servers that strip Authorization (Apache + CGI/FastCGI).
            request = request.bearer_auth(token).header("X-Pyro-Token", token);
        } else if let (Some(user), Some(password)) =
            (&self.tunnel.http_user, &self.tunnel.http_password)
        {
            if !user.is_empty() {
                request = request.basic_auth(user, Some(password));
            }
        }

        let mut response = request.send().await.map_err(|error| {
            if error.is_timeout() {
                PyroError::Tunnel(crate::tr!("db.tunnel.__10", request_id = request_id))
            } else {
                PyroError::Tunnel(crate::tr!("db.tunnel.__11", request_id = request_id))
            }
        })?;
        let status = response.status();
        let db_tls_off = response
            .headers()
            .get(DB_TLS_HEADER)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.trim().eq_ignore_ascii_case("off"));
        let caps = response
            .headers()
            .get(CAPS_HEADER)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default();
        let has_cap = |name: &str| {
            caps.split(',')
                .any(|cap| cap.trim().eq_ignore_ascii_case(name))
        };
        self.stop_on_error
            .store(has_cap(CAP_STOP_ON_ERROR), Ordering::Relaxed);
        self.stream_results
            .store(has_cap(CAP_STREAM), Ordering::Relaxed);
        let max_bytes = self
            .tunnel
            .max_response_bytes
            .unwrap_or(DEFAULT_MAX_RESPONSE_BYTES)
            .clamp(1024, HARD_MAX_RESPONSE_BYTES);
        if response
            .content_length()
            .is_some_and(|length| length > max_bytes as u64)
        {
            return Err(PyroError::Tunnel(crate::tr!(
                "db.tunnel.__12",
                max_bytes = max_bytes
            )));
        }
        let mut body = Vec::new();
        let mut interrupted = None;
        loop {
            let chunk = match response.chunk().await {
                Ok(Some(chunk)) => chunk,
                Ok(None) => break,
                Err(error) if on_body.is_some() && status.is_success() => {
                    interrupted = Some(StreamInterruption {
                        timed_out: error.is_timeout(),
                        request_id: request_id.clone(),
                    });
                    break;
                }
                Err(_) => {
                    return Err(PyroError::Tunnel(crate::tr!(
                        "db.tunnel.__13",
                        request_id = request_id
                    )))
                }
            };
            if body.len().saturating_add(chunk.len()) > max_bytes {
                return Err(PyroError::Tunnel(crate::tr!(
                    "db.tunnel.__12",
                    max_bytes = max_bytes
                )));
            }
            body.extend_from_slice(&chunk);
            if status.is_success() {
                if let Some(callback) = on_body.as_mut() {
                    callback(&body);
                }
            }
        }

        if !status.is_success() {
            // Check if server returned a PyroTunnel binary error packet
            if body.len() >= 10 {
                let mut offset = 0;
                if let Ok(magic) = read_u32_be(&body, &mut offset) {
                    if magic == PYRO_TUNNEL_MAGIC {
                        let _version = read_u16_be(&body, &mut offset);
                        if let Ok(err_code) = read_u32_be(&body, &mut offset) {
                            if let Ok(msg) = read_string_block(&body, &mut offset) {
                                let hint = tunnel_error_hint(err_code);
                                return Err(PyroError::Tunnel(crate::tr!(
                                    "db.tunnel.__14",
                                    err_code = err_code,
                                    msg = msg,
                                    status = status,
                                    request_id = request_id,
                                    hint = hint
                                )));
                            }
                        }
                    }
                }
            }

            let text_snippet = String::from_utf8_lossy(&body);
            let cleaned = extract_html_error_text(&text_snippet);
            if !cleaned.is_empty() {
                return Err(PyroError::Tunnel(crate::tr!(
                    "db.tunnel.__15",
                    status = status,
                    cleaned = cleaned,
                    request_id = request_id
                )));
            }

            return Err(PyroError::Tunnel(crate::tr!(
                "db.tunnel.__16",
                status = status,
                request_id = request_id
            )));
        }

        Ok(TunnelResponse {
            body,
            db_tls_off,
            interrupted,
        })
    }
}

fn check_request_size(form: &[(String, String)]) -> Result<(), PyroError> {
    let request_bytes = form
        .iter()
        .map(|(key, value)| key.len() + value.len())
        .sum::<usize>();
    if request_bytes > MAX_REQUEST_BYTES {
        return Err(PyroError::Tunnel(crate::tr!("db.tunnel.__17").into()));
    }
    Ok(())
}

/// Sees the body received so far after each chunk of a streamed response.
type BodyObserver<'a> = dyn FnMut(&[u8]) + Send + 'a;

/// A streamed body that stopped before the tunnel finished it.
struct StreamInterruption {
    timed_out: bool,
    request_id: String,
}

impl StreamInterruption {
    fn into_error(self) -> PyroError {
        let id = self.request_id;
        PyroError::Tunnel(if self.timed_out {
            crate::tr!("db.tunnel.__18", id = id)
        } else {
            crate::tr!("db.tunnel.__19", id = id)
        })
    }
}

/// Follows a streamed batch response as it arrives and tells where each
/// complete result ends, without decoding cells. A result is complete once its
/// trailing delimiter byte arrived (the tunnel flushes right after it).
#[derive(Default)]
struct BatchScanner {
    header_seen: bool,
    /// Bytes up to the end of the last complete result.
    offset: usize,
    ended: bool,
    /// Elapsed ms of the script when each result completed.
    finished_at: Vec<u64>,
    durations: Vec<u64>,
    /// Body length at the last scan that found nothing new.
    stalled_at: usize,
}

impl BatchScanner {
    /// Scans `body` (all bytes so far); returns whether new results completed.
    fn advance(&mut self, body: &[u8], elapsed_ms: u64) -> bool {
        if self.ended {
            return false;
        }
        if !self.header_seen {
            if body.len() < 10 {
                return false;
            }
            self.header_seen = true;
            self.offset = 10;
            self.stalled_at = 10;
            if body[6..10] != [0, 0, 0, 0] {
                self.ended = true; // connection error: a message, no results
                return false;
            }
        }
        // A big result arrives over many chunks; rescanning it from its start on
        // each one would be quadratic. Retry when a chunk ends like a result
        // does (the delimiter is flushed last) or the pending part doubled.
        let ends_like_result = matches!(body.last(), Some(0x00 | 0x01));
        let scanned = self.stalled_at.saturating_sub(self.offset).max(32 * 1024);
        if !ends_like_result && body.len() - self.offset < 2 * scanned {
            return false;
        }
        let before = self.finished_at.len();
        while let Some((next, last)) = skip_result(body, self.offset) {
            self.offset = next;
            let previous = self.finished_at.last().copied().unwrap_or(0);
            self.finished_at.push(elapsed_ms);
            self.durations.push(elapsed_ms.saturating_sub(previous));
            if last {
                self.ended = true;
                break;
            }
        }
        self.stalled_at = body.len();
        self.finished_at.len() > before
    }

    fn header_seen(&self) -> bool {
        self.header_seen
    }

    fn completed(&self) -> usize {
        self.finished_at.len()
    }

    fn complete_len(&self) -> usize {
        self.offset
    }

    fn durations(&self) -> &[u64] {
        &self.durations
    }
}

/// Skips one complete result starting at `offset`; `None` while incomplete.
/// Returns the offset after its delimiter and whether it was the last one.
fn skip_result(data: &[u8], offset: usize) -> Option<(usize, bool)> {
    let u32_at = |at: usize| -> Option<u32> {
        Some(u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?))
    };
    let skip_block = |at: usize| -> Option<usize> {
        let first = *data.get(at)?;
        let (len, start) = if first == 0xFE {
            (u32_at(at + 1)? as usize, at + 5)
        } else {
            (first as usize, at + 1)
        };
        let end = start.checked_add(len)?;
        (end <= data.len()).then_some(end)
    };

    let errno = u32_at(offset)?;
    let num_fields = u32_at(offset + 20)? as usize;
    let num_rows = u32_at(offset + 24)? as usize;
    if num_fields > MAX_TUNNEL_FIELDS || num_rows > MAX_TUNNEL_ROWS {
        return None;
    }
    let mut at = offset + 28;
    if errno > 0 || num_fields == 0 {
        at = skip_block(at)?;
    } else {
        for _ in 0..num_fields {
            at = skip_block(skip_block(at)?)? + 8;
        }
        for _ in 0..num_rows.saturating_mul(num_fields) {
            if *data.get(at)? == 0xFF {
                at += 1;
            } else {
                at = skip_block(at)?;
            }
        }
    }
    let delimiter = *data.get(at)?;
    // Only the delimiter decides the end: with `continueOnError` an error packet is
    // followed by `\x01` and more results (#37). In stop mode the tunnel always ends
    // an error with `\x00`, so it is still the last one there.
    Some((at + 1, delimiter == 0x00))
}

/// Successful tunnel response plus the metadata carried in HTTP headers.
struct TunnelResponse {
    body: Vec<u8>,
    /// `X-Pyro-Db-Tls: off`: the tunnel → database hop is plain text.
    db_tls_off: bool,
    /// Streamed body cut short (timeout or broken connection).
    interrupted: Option<StreamInterruption>,
}

fn extract_html_error_text(html: &str) -> String {
    let lower = html.to_ascii_lowercase();
    if let Some(start) = lower.find("<title>") {
        if let Some(end) = lower[start..].find("</title>") {
            let title = &html[start + 7..start + end];
            let clean = title
                .replace('\n', " ")
                .replace('\r', "")
                .trim()
                .to_string();
            if !clean.is_empty() && clean.len() < 120 {
                return clean;
            }
        }
    }
    if let Some(start) = lower.find("<h1>") {
        if let Some(end) = lower[start..].find("</h1>") {
            let h1 = &html[start + 4..start + end];
            let clean = h1.replace('\n', " ").replace('\r', "").trim().to_string();
            if !clean.is_empty() && clean.len() < 120 {
                return clean;
            }
        }
    }
    String::new()
}

fn validate_endpoint(endpoint: &str) -> Result<(), PyroError> {
    let url = reqwest::Url::parse(endpoint)
        .map_err(|_| PyroError::Tunnel(crate::tr!("db.tunnel.__20").into()))?;
    let is_loopback = url.host_str().is_some_and(is_loopback_host);
    if url.scheme() != "https" && !(url.scheme() == "http" && is_loopback) {
        return Err(PyroError::Tunnel(crate::tr!("db.tunnel.__21").into()));
    }
    if url.username() != "" || url.password().is_some() || url.fragment().is_some() {
        return Err(PyroError::Tunnel(crate::tr!("db.tunnel.__22").into()));
    }
    Ok(())
}

fn is_loopback_host(host: &str) -> bool {
    let host = host.trim_start_matches('[').trim_end_matches(']');
    host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<IpAddr>()
            .map(|address| address.is_loopback())
            .unwrap_or(false)
}

fn next_request_id() -> String {
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let sequence = REQUEST_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    format!("pyro-{timestamp:x}-{sequence:x}")
}

// Helper: read a Block from bytes at offset
fn read_block<'a>(data: &'a [u8], offset: &mut usize) -> Result<&'a [u8], PyroError> {
    if *offset >= data.len() {
        return Err(PyroError::Tunnel(crate::tr!("db.tunnel._b1")));
    }
    let first = data[*offset];
    *offset += 1;

    let len = if first == 0xFE {
        if *offset + 4 > data.len() {
            return Err(PyroError::Tunnel(crate::tr!("db.tunnel._b2")));
        }
        let bytes: [u8; 4] = match data[*offset..*offset + 4].try_into() {
            Ok(b) => b,
            Err(_) => return Err(PyroError::Tunnel(crate::tr!("db.tunnel._b3").into())),
        };
        *offset += 4;
        u32::from_be_bytes(bytes) as usize
    } else {
        first as usize
    };

    if *offset > data.len() || len > data.len() - *offset {
        return Err(PyroError::Tunnel(crate::tr!(
            "db.tunnel.__23",
            len = len,
            v1 = data.len().saturating_sub(*offset)
        )));
    }

    let slice = &data[*offset..*offset + len];
    *offset += len;
    Ok(slice)
}

fn read_string_block(data: &[u8], offset: &mut usize) -> Result<String, PyroError> {
    let slice = read_block(data, offset)?;
    Ok(String::from_utf8_lossy(slice).to_string())
}

fn read_u64_be(data: &[u8], offset: &mut usize) -> Result<u64, PyroError> {
    if *offset + 8 > data.len() {
        return Err(PyroError::Tunnel(crate::tr!("db.tunnel._b4")));
    }
    let bytes: [u8; 8] = match data[*offset..*offset + 8].try_into() {
        Ok(b) => b,
        Err(_) => return Err(PyroError::Tunnel(crate::tr!("db.tunnel._b5").into())),
    };
    *offset += 8;
    Ok(u64::from_be_bytes(bytes))
}

fn read_u32_be(data: &[u8], offset: &mut usize) -> Result<u32, PyroError> {
    if *offset + 4 > data.len() {
        return Err(PyroError::Tunnel(crate::tr!("db.tunnel._b6")));
    }
    let bytes: [u8; 4] = match data[*offset..*offset + 4].try_into() {
        Ok(b) => b,
        Err(_) => return Err(PyroError::Tunnel(crate::tr!("db.tunnel._b7").into())),
    };
    *offset += 4;
    Ok(u32::from_be_bytes(bytes))
}

fn read_u16_be(data: &[u8], offset: &mut usize) -> Result<u16, PyroError> {
    if *offset + 2 > data.len() {
        return Err(PyroError::Tunnel(crate::tr!("db.tunnel._b8")));
    }
    let bytes: [u8; 2] = match data[*offset..*offset + 2].try_into() {
        Ok(b) => b,
        Err(_) => return Err(PyroError::Tunnel(crate::tr!("db.tunnel._b9").into())),
    };
    *offset += 2;
    Ok(u16::from_be_bytes(bytes))
}

fn engine_error_label(engine: DbEngine) -> &'static str {
    match engine {
        DbEngine::MySql => "MySQL",
        DbEngine::Postgres => "PostgreSQL",
        DbEngine::Sqlite => "SQLite",
        DbEngine::Oracle => "Oracle",
        DbEngine::Firebird => "Firebird",
        DbEngine::SqlServer => "SQL Server",
        DbEngine::DuckDb => "DuckDB",
    }
}

fn parse_header(data: &[u8], offset: &mut usize, engine: DbEngine) -> Result<u32, PyroError> {
    if data.len() < 10 {
        return Err(PyroError::Tunnel(crate::tr!(
            "db.tunnel.__24",
            data_len = data.len()
        )));
    }
    let magic = read_u32_be(data, offset)?;
    if magic != PYRO_TUNNEL_MAGIC {
        return Err(PyroError::Tunnel(crate::tr!(
            "db.tunnel.__25",
            magic = format!("{:08X}", magic),
            pyro_tunnel_magic = format!("{:08X}", PYRO_TUNNEL_MAGIC)
        )));
    }
    let version = read_u16_be(data, offset)?;
    if version != PYRO_TUNNEL_VERSION {
        return Err(PyroError::Tunnel(crate::tr!(
            "db.tunnel.__26",
            version = version,
            pyro_tunnel_version = PYRO_TUNNEL_VERSION
        )));
    }
    let errno = read_u32_be(data, offset)?;

    if errno > 0 {
        let error_msg = read_string_block(data, offset)
            .map_err(|_| PyroError::Tunnel(crate::tr!("db.tunnel.__27", errno = errno)))?;
        let hint = tunnel_error_hint(errno);
        return Err(PyroError::Database(format!(
            "{} Error [{}]: {}{}",
            engine_error_label(engine),
            errno,
            error_msg,
            hint
        )));
    }

    Ok(errno)
}

pub fn parse_connect_response(data: &[u8]) -> Result<(String, String), PyroError> {
    parse_connect_response_for(data, DbEngine::MySql)
}

pub fn parse_connect_response_for(
    data: &[u8],
    engine: DbEngine,
) -> Result<(String, String), PyroError> {
    let mut offset = 0;
    parse_header(data, &mut offset, engine)?;

    let host_info = read_string_block(data, &mut offset)?;
    let _proto_info = read_string_block(data, &mut offset)?;
    let server_info = read_string_block(data, &mut offset)?;

    Ok((server_info, host_info))
}

/// How cells are decoded: by engine and, on Firebird, with the profile's
/// legacy charset for `CHARACTER SET NONE` columns.
#[derive(Debug, Clone, Copy)]
pub struct DecodeContext {
    pub engine: DbEngine,
    pub legacy_encoding: &'static encoding_rs::Encoding,
}

impl From<DbEngine> for DecodeContext {
    fn from(engine: DbEngine) -> Self {
        Self {
            engine,
            legacy_encoding: crate::db::firebird::row::resolve_legacy_encoding(None),
        }
    }
}

pub fn parse_query_response(
    data: &[u8],
    total_elapsed: u64,
    engine: impl Into<DecodeContext>,
) -> Result<Vec<QueryExecutionResult>, PyroError> {
    match parse_query_batch(data, total_elapsed, engine)? {
        (_, Some(failure)) => Err(failure.into_error()),
        (results, None) => Ok(results),
    }
}

/// A query of a batch that the database rejected.
#[derive(Debug)]
pub struct QueryFailure {
    errno: u32,
    message: String,
}

impl QueryFailure {
    fn describe(&self) -> String {
        crate::tr!("db.tunnel.__28", errno = self.errno, message = self.message)
    }

    fn into_error(self) -> PyroError {
        PyroError::Database(self.describe())
    }
}

/// Parses a batch response: the results before the first failing query, plus
/// that failure (the tunnel stops there).
pub fn parse_query_batch(
    data: &[u8],
    total_elapsed: u64,
    engine: impl Into<DecodeContext>,
) -> Result<(Vec<QueryExecutionResult>, Option<QueryFailure>), PyroError> {
    let mut results = Vec::new();
    for outcome in parse_query_outcomes(data, total_elapsed, engine)? {
        match outcome {
            Ok(result) => results.push(result),
            Err(failure) => return Ok((results, Some(failure))),
        }
    }
    Ok((results, None))
}

/// Every statement result of a batch, failed ones included: with `continueOnError`
/// the tunnel keeps answering after an error packet (separated by `\x01`).
pub fn parse_query_outcomes(
    data: &[u8],
    total_elapsed: u64,
    engine: impl Into<DecodeContext>,
) -> Result<Vec<Result<QueryExecutionResult, QueryFailure>>, PyroError> {
    let context: DecodeContext = engine.into();
    let engine = context.engine;
    let mut offset = 0;
    parse_header(data, &mut offset, engine)?;

    let mut results = Vec::new();

    while offset < data.len() {
        // Result header: errno (4) + affected_rows (8) + insert_id (8) + num_fields (4) + num_rows (4) = 28 bytes
        if offset + 28 > data.len() {
            return Err(PyroError::Tunnel(crate::tr!("db.tunnel._b10").into()));
        }

        let errno = read_u32_be(data, &mut offset)?;
        let affected_rows = read_u64_be(data, &mut offset)?;
        let _insert_id = read_u64_be(data, &mut offset)?;
        let num_fields = read_u32_be(data, &mut offset)? as usize;
        let num_rows = read_u32_be(data, &mut offset)? as usize;
        if num_fields > MAX_TUNNEL_FIELDS || num_rows > MAX_TUNNEL_ROWS {
            return Err(PyroError::Tunnel(crate::tr!(
                "db.tunnel.__29",
                num_fields = num_fields,
                num_rows = num_rows
            )));
        }

        if errno > 0 {
            let err_msg = read_string_block(data, &mut offset)
                .map_err(|_| PyroError::Tunnel(crate::tr!("db.tunnel.__27", errno = errno)))?;
            results.push(Err(QueryFailure {
                errno,
                message: err_msg,
            }));
        } else if num_fields > 0 {
            let mut col_names = Vec::with_capacity(num_fields);
            let mut col_types = Vec::with_capacity(num_fields);
            let mut col_flags = Vec::with_capacity(num_fields);

            for _ in 0..num_fields {
                let field_name = read_string_block(data, &mut offset)?;
                let _table_name = read_string_block(data, &mut offset)?;
                let ftype = read_u16_be(data, &mut offset)?;
                let flags = read_u16_be(data, &mut offset)?;
                let _length = read_u32_be(data, &mut offset)?;

                col_names.push(field_name);
                col_types.push(ftype);
                col_flags.push(flags);
            }

            let mut rows = Vec::with_capacity(num_rows);
            for _ in 0..num_rows {
                let mut row = Vec::with_capacity(num_fields.min(1000));
                for col_idx in 0..num_fields {
                    if offset >= data.len() {
                        return Err(PyroError::Tunnel(crate::tr!("db.tunnel._b11")));
                    }
                    if data[offset] == 0xFF {
                        offset += 1;
                        row.push(Value::Null);
                    } else {
                        let cell_bytes = read_block(data, &mut offset)?;
                        let ftype = col_types.get(col_idx).copied().unwrap_or(253);
                        let flags = col_flags.get(col_idx).copied().unwrap_or(0);
                        row.push(match engine {
                            DbEngine::MySql => decode_mysql_cell(ftype, flags, cell_bytes),
                            DbEngine::Sqlite => decode_sqlite_cell(ftype, cell_bytes),
                            DbEngine::Firebird => crate::db::firebird::row::tunnel_cell(
                                ftype,
                                col_names.get(col_idx).map_or("", String::as_str),
                                cell_bytes,
                                context.legacy_encoding,
                            ),
                            DbEngine::Oracle => {
                                let text = String::from_utf8_lossy(cell_bytes).into_owned();
                                if ftype == 2 {
                                    // Safe JS integers as Number; large integers and decimals stay String for exact precision.
                                    if let Ok(n) = text.parse::<i64>() {
                                        if (-9_007_199_254_740_991..=9_007_199_254_740_991)
                                            .contains(&n)
                                        {
                                            serde_json::json!(n)
                                        } else {
                                            Value::String(text)
                                        }
                                    } else {
                                        Value::String(text)
                                    }
                                } else {
                                    Value::String(text)
                                }
                            }
                            DbEngine::DuckDb => {
                                Value::String(String::from_utf8_lossy(cell_bytes).into_owned())
                            }
                            DbEngine::Postgres => crate::db::postgres::row::tunnel_cell(
                                ftype,
                                String::from_utf8_lossy(cell_bytes).into_owned(),
                            ),
                            DbEngine::SqlServer => {
                                crate::db::sqlserver::row::tunnel_cell(ftype, cell_bytes)
                            }
                        });
                    }
                }
                rows.push(row);
            }

            if engine == DbEngine::Firebird {
                col_names = col_names
                    .iter()
                    .map(|name| crate::db::firebird::row::display_column_name(name))
                    .collect();
            }
            results.push(Ok(QueryExecutionResult {
                columns: col_names,
                rows,
                affected_rows,
                execution_time_ms: total_elapsed,
                message: crate::tr!("db.tunnel._b12", num_rows = num_rows),
                warning: None,
            }));
        } else {
            let info = read_string_block(data, &mut offset).unwrap_or_default();
            results.push(Ok(QueryExecutionResult {
                columns: vec![],
                rows: vec![],
                affected_rows,
                execution_time_ms: total_elapsed,
                message: if !info.is_empty() {
                    info
                } else {
                    crate::tr!("db.tunnel._b13", affected_rows = affected_rows)
                },
                warning: None,
            }));
        }

        if offset < data.len() {
            let delim = data[offset];
            offset += 1;
            if delim == 0x00 {
                break;
            }
        }
    }

    Ok(results)
}

/// MariaDB/MySQL cells: the field type code from the server decides the JSON type.
fn decode_mysql_cell(ftype: u16, flags: u16, cell_bytes: &[u8]) -> Value {
    // Handle BIT type (16) or binary non-UTF8 payloads cleanly
    if ftype == 16 && !cell_bytes.is_empty() && cell_bytes.len() <= 8 {
        let mut bit_val: u64 = 0;
        for &b in cell_bytes {
            bit_val = (bit_val << 8) | (b as u64);
        }
        return Value::Number(bit_val.into());
    }

    if (flags & 128) != 0 && std::str::from_utf8(cell_bytes).is_err() {
        let mut hex_str = String::with_capacity(2 + cell_bytes.len() * 2);
        hex_str.push_str("0x");
        for &b in cell_bytes {
            use std::fmt::Write;
            let _ = write!(&mut hex_str, "{b:02X}");
        }
        return Value::String(hex_str);
    }

    let s = String::from_utf8_lossy(cell_bytes).to_string();

    match ftype {
        1 | 2 | 3 | 8 | 9 | 13 => {
            if let Ok(n) = s.parse::<i64>() {
                Value::Number(n.into())
            } else if let Ok(u) = s.parse::<u64>() {
                Value::Number(u.into())
            } else {
                Value::String(s)
            }
        }
        0 | 4 | 5 | 246 => {
            if let Ok(n) = s.parse::<i64>() {
                Value::Number(n.into())
            } else if let Ok(u) = s.parse::<u64>() {
                Value::Number(u.into())
            } else if let Ok(f) = s.parse::<f64>() {
                if f.is_finite()
                    && f.fract() == 0.0
                    && f >= (i64::MIN as f64)
                    && f <= (i64::MAX as f64)
                {
                    Value::Number((f as i64).into())
                } else if let Some(num) = serde_json::Number::from_f64(f) {
                    Value::Number(num)
                } else {
                    Value::String(s)
                }
            } else {
                Value::String(s)
            }
        }
        245 => {
            if let Ok(json_v) = serde_json::from_str::<Value>(&s) {
                json_v
            } else {
                Value::String(s)
            }
        }
        _ => Value::String(s),
    }
}

/// SQLite type codes (`SQLITE3_*` constants) reported by `pyro_tunnel_sqlite.php`.
const SQLITE_INTEGER: u16 = 1;
const SQLITE_FLOAT: u16 = 2;

/// SQLite cells: the tunnel reports one storage class per column; a value
/// that does not parse as that class (mixed affinity) is kept as text.
fn decode_sqlite_cell(ftype: u16, cell_bytes: &[u8]) -> Value {
    let Ok(text) = std::str::from_utf8(cell_bytes) else {
        return Value::String(crate::db::query::display_bytes(cell_bytes));
    };
    let number = match ftype {
        SQLITE_INTEGER => text.parse::<i64>().ok().map(Value::from),
        SQLITE_FLOAT => text
            .parse::<f64>()
            .ok()
            .and_then(serde_json::Number::from_f64)
            .map(Value::Number),
        _ => None,
    };
    number.unwrap_or_else(|| Value::String(text.to_string()))
}

/// Prefixes the cancellation tag the tunnel looks for in the process list.
fn tag_query(sql: &str, query_id: Option<&str>) -> String {
    match query_id {
        Some(qid) => format!("/*pyro_qid:{qid}*/ {sql}"),
        None => sql.to_string(),
    }
}

/// Splits an editor script into statements, dropping comment-only chunks
/// (the server would reject them as an empty query).
fn split_script(sql: &str, engine: DbEngine) -> Vec<String> {
    split_sql_statements_for_engine(sql, engine)
        .into_iter()
        .filter(|stmt| !tokenize_sql(stmt).is_empty())
        .collect()
}

/// Reduces a script's results to what the editor shows, matching the direct
/// backend: the first result set (a later failure becomes a warning), or the
/// affected-row total when the script starts with a non-query statement.
fn merge_script_results(
    mut results: Vec<QueryExecutionResult>,
    failure: Option<QueryFailure>,
    elapsed: u64,
) -> Result<QueryExecutionResult, PyroError> {
    let has_result_set = results.first().is_some_and(|r| !r.columns.is_empty());
    if has_result_set {
        let mut first = results.swap_remove(0);
        first.warning = failure.map(|f| crate::tr!("db.tunnel.__30", v0 = f.describe()));
        return Ok(first);
    }
    if let Some(failure) = failure {
        return Err(failure.into_error());
    }
    let count = results.len();
    let affected: u64 = results.iter().map(|r| r.affected_rows).sum();
    Ok(QueryExecutionResult {
        columns: vec![],
        rows: vec![],
        affected_rows: affected,
        execution_time_ms: elapsed,
        message: crate::tr!(
            "db.tunnel.__31",
            count = count,
            affected = affected,
            elapsed = elapsed
        ),
        warning: None,
    })
}

/// Actionable guidance for tunnel error codes caused by server-side configuration.
fn tunnel_error_hint(err_code: u32) -> String {
    match err_code {
        212 => crate::tr!("db.tunnel.__32"),
        215 => crate::tr!("db.tunnel.__33"),
        206 => crate::tr!("db.tunnel.__34"),
        218 => crate::tr!("db.tunnel.__35"),
        219 => crate::tr!("db.tunnel.__36"),
        217 => crate::tr!("db.tunnel.__37"),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use tokio::time::sleep;

    fn build_packet_header(magic: u32, version: u16, errno: u32) -> Vec<u8> {
        let mut buf = Vec::new();
        buf.extend_from_slice(&magic.to_be_bytes());
        buf.extend_from_slice(&version.to_be_bytes());
        buf.extend_from_slice(&errno.to_be_bytes());
        buf
    }

    fn append_result_header(
        buf: &mut Vec<u8>,
        errno: u32,
        affected_rows: u64,
        insert_id: u64,
        num_fields: u32,
        num_rows: u32,
    ) {
        buf.extend_from_slice(&errno.to_be_bytes());
        buf.extend_from_slice(&affected_rows.to_be_bytes());
        buf.extend_from_slice(&insert_id.to_be_bytes());
        buf.extend_from_slice(&num_fields.to_be_bytes());
        buf.extend_from_slice(&num_rows.to_be_bytes());
    }

    fn append_field(
        buf: &mut Vec<u8>,
        name: &[u8],
        table: &[u8],
        ftype: u16,
        flags: u16,
        length: u32,
    ) {
        append_block(buf, name);
        append_block(buf, table);
        buf.extend_from_slice(&ftype.to_be_bytes());
        buf.extend_from_slice(&flags.to_be_bytes());
        buf.extend_from_slice(&length.to_be_bytes());
    }

    fn append_block(buf: &mut Vec<u8>, data: &[u8]) {
        if data.len() < 254 {
            buf.push(data.len() as u8);
        } else {
            buf.push(0xFE);
            buf.extend_from_slice(&(data.len() as u32).to_be_bytes());
        }
        buf.extend_from_slice(data);
    }

    fn sqlite_result(cells: &[(u16, Option<&[u8]>)]) -> Vec<u8> {
        let mut buf = build_packet_header(PYRO_TUNNEL_MAGIC, PYRO_TUNNEL_VERSION, 0);
        append_result_header(&mut buf, 0, 0, 0, cells.len() as u32, 1);
        for (index, (ftype, _)) in cells.iter().enumerate() {
            append_field(&mut buf, format!("c{index}").as_bytes(), b"", *ftype, 0, 0);
        }
        for (_, value) in cells {
            match value {
                Some(bytes) => append_block(&mut buf, bytes),
                None => buf.push(0xFF),
            }
        }
        buf.push(0x00);
        buf
    }

    #[test]
    fn sqlite_cells_are_decoded_by_value() {
        let body = sqlite_result(&[
            (SQLITE_INTEGER, Some(b"42")),
            (SQLITE_FLOAT, Some(b"2.5")),
            (3, Some(b"007")),
            (4, Some(&[0x00, 0xFF])),
            (SQLITE_INTEGER, Some(b"mixto")),
            (3, None),
        ]);
        let results = parse_query_response(&body, 1, DbEngine::Sqlite).unwrap();
        assert_eq!(
            results[0].rows[0],
            vec![
                serde_json::json!(42),
                serde_json::json!(2.5),
                serde_json::json!("007"),
                serde_json::json!("0x00FF"),
                serde_json::json!("mixto"),
                Value::Null,
            ]
        );
    }

    #[tokio::test]
    async fn sqlite_tunnel_names_the_remote_file() {
        let (url, server) = mock_http_response("200 OK", Vec::new(), Duration::ZERO).await;
        let mut client = tunnel_config(url, None);
        client.config.engine = DbEngine::Sqlite;
        client.config.file_path = Some("/srv/data/app.sqlite3".into());
        let _ = client.execute_queries(&["SELECT 1"], Some("main")).await;
        let request = server.await.unwrap();
        assert!(
            request.contains("dbfile=%2fsrv%2fdata%2fapp.sqlite3"),
            "{request}"
        );
    }

    #[test]
    fn test_connect_success() {
        let mut buf = build_packet_header(PYRO_TUNNEL_MAGIC, PYRO_TUNNEL_VERSION, 0);
        append_block(&mut buf, b"Localhost via UNIX socket");
        append_block(&mut buf, b"10");
        append_block(&mut buf, b"10.11.8-MariaDB");

        let (server_info, host_info) = parse_connect_response(&buf).expect("Should parse connect");
        assert_eq!(server_info, "10.11.8-MariaDB");
        assert_eq!(host_info, "Localhost via UNIX socket");
    }

    #[test]
    fn rejects_unsupported_tunnel_version_header() {
        let mut buf = build_packet_header(PYRO_TUNNEL_MAGIC, 99, 0);
        append_block(&mut buf, b"localhost");
        append_block(&mut buf, b"10");
        append_block(&mut buf, b"MariaDB");
        assert!(parse_connect_response(&buf).is_err());
    }

    #[test]
    fn test_connect_error() {
        let mut buf = build_packet_header(PYRO_TUNNEL_MAGIC, PYRO_TUNNEL_VERSION, 1045);
        append_block(&mut buf, b"Access denied for user 'root'@'localhost'");

        let result = parse_connect_response(&buf);
        assert!(result.is_err());
        let err_msg = result.unwrap_err().to_string();
        assert!(err_msg.contains("1045"));
        assert!(err_msg.contains("Access denied"));
    }

    #[test]
    fn test_connect_error_uses_engine_name() {
        let mut buf = build_packet_header(PYRO_TUNNEL_MAGIC, PYRO_TUNNEL_VERSION, 2002);
        append_block(&mut buf, b"auth failed");

        for (engine, expected) in [
            (DbEngine::Postgres, "PostgreSQL Error [2002]"),
            (DbEngine::Firebird, "Firebird Error [2002]"),
            (DbEngine::SqlServer, "SQL Server Error [2002]"),
            (DbEngine::Oracle, "Oracle Error [2002]"),
            (DbEngine::Sqlite, "SQLite Error [2002]"),
        ] {
            let err = parse_connect_response_for(&buf, engine)
                .unwrap_err()
                .to_string();
            assert!(
                err.contains(expected),
                "expected `{expected}` in `{err}` for {engine:?}"
            );
            assert!(
                !err.contains("MySQL Error"),
                "unexpected MySQL prefix in `{err}` for {engine:?}"
            );
        }
    }

    #[test]
    fn test_query_success_with_rows_and_null() {
        let mut buf = build_packet_header(PYRO_TUNNEL_MAGIC, PYRO_TUNNEL_VERSION, 0);
        append_result_header(&mut buf, 0, 2, 0, 2, 2);

        // Field 1: id (INT = 3)
        append_field(&mut buf, b"id", b"users", 3, 0, 11);
        // Field 2: name (VARCHAR = 253)
        append_field(&mut buf, b"name", b"users", 253, 0, 255);

        // Row 1: id = 1, name = "Alice"
        append_block(&mut buf, b"1");
        append_block(&mut buf, b"Alice");

        // Row 2: id = 2, name = NULL (0xFF)
        append_block(&mut buf, b"2");
        buf.push(0xFF); // NULL

        buf.push(0x00); // termination delimiter

        let results =
            parse_query_response(&buf, 10, DbEngine::MySql).expect("Should parse query response");
        assert_eq!(results.len(), 1);
        let res = &results[0];
        assert_eq!(res.columns, vec!["id", "name"]);
        assert_eq!(res.rows.len(), 2);
        assert_eq!(res.rows[0][0], serde_json::json!(1));
        assert_eq!(res.rows[0][1], serde_json::json!("Alice"));
        assert_eq!(res.rows[1][0], serde_json::json!(2));
        assert_eq!(res.rows[1][1], serde_json::Value::Null);
    }

    #[test]
    fn test_query_accepts_twenty_thousand_rows_and_rejects_more() {
        let mut buf = build_packet_header(PYRO_TUNNEL_MAGIC, PYRO_TUNNEL_VERSION, 0);
        append_result_header(&mut buf, 0, 20_000, 0, 1, 20_000);
        append_field(&mut buf, b"id", b"rows", 3, 0, 11);

        for _ in 0..20_000 {
            append_block(&mut buf, b"1");
        }
        buf.push(0);

        let results = parse_query_response(&buf, 1, DbEngine::MySql).unwrap();
        assert_eq!(results[0].rows.len(), 20_000);

        let mut oversized = build_packet_header(PYRO_TUNNEL_MAGIC, PYRO_TUNNEL_VERSION, 0);
        append_result_header(&mut oversized, 0, 20_001, 0, 1, 20_001);
        assert!(parse_query_response(&oversized, 1, DbEngine::MySql).is_err());
    }

    #[test]
    fn test_query_preserves_utf8_and_multiple_columns() {
        let mut buf = build_packet_header(PYRO_TUNNEL_MAGIC, PYRO_TUNNEL_VERSION, 0);
        append_result_header(&mut buf, 0, 1, 0, 2, 1);
        for name in ["name", "city"] {
            append_field(&mut buf, name.as_bytes(), b"users", 253, 0, 255);
        }
        append_block(&mut buf, "Ángela 東京".as_bytes());
        append_block(&mut buf, "München".as_bytes());
        buf.push(0);

        let result = parse_query_response(&buf, 1, DbEngine::MySql).unwrap();
        assert_eq!(result[0].columns, vec!["name", "city"]);
        assert_eq!(result[0].rows[0], vec!["Ángela 東京", "München"]);
    }

    #[test]
    fn test_query_empty_result() {
        let mut buf = build_packet_header(PYRO_TUNNEL_MAGIC, PYRO_TUNNEL_VERSION, 0);
        append_result_header(&mut buf, 0, 0, 0, 1, 0);
        append_field(&mut buf, b"empty_col", b"tbl", 253, 0, 10);
        buf.push(0x00);

        let results =
            parse_query_response(&buf, 5, DbEngine::MySql).expect("Should parse empty result");
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].rows.len(), 0);
        assert_eq!(results[0].columns, vec!["empty_col"]);
    }

    #[test]
    fn test_query_error_response() {
        let mut buf = build_packet_header(PYRO_TUNNEL_MAGIC, PYRO_TUNNEL_VERSION, 0);
        append_result_header(&mut buf, 1146, 0, 0, 0, 0);
        append_block(&mut buf, b"Table 'test.non_existent' doesn't exist");

        let res = parse_query_response(&buf, 8, DbEngine::MySql);
        assert!(res.is_err());
        let err_msg = res.unwrap_err().to_string();
        assert!(err_msg.contains("1146"));
        assert!(err_msg.contains("doesn't exist"));
    }

    #[test]
    fn test_large_value_block() {
        let mut buf = build_packet_header(PYRO_TUNNEL_MAGIC, PYRO_TUNNEL_VERSION, 0);
        append_result_header(&mut buf, 0, 1, 0, 1, 1);
        append_field(&mut buf, b"long_text", b"t", 253, 0, 1000);

        let large_string = "X".repeat(500);
        append_block(&mut buf, large_string.as_bytes());

        buf.push(0x00);

        let results = parse_query_response(&buf, 12, DbEngine::MySql)
            .expect("Should parse large value block");
        assert_eq!(
            results[0].rows[0][0],
            serde_json::Value::String(large_string)
        );
    }

    #[test]
    fn test_malformed_truncated_data_never_panics() {
        // Less than 10 bytes
        let truncated = vec![0u8; 6];
        assert!(parse_connect_response(&truncated).is_err());
        assert!(parse_query_response(&truncated, 0, DbEngine::MySql).is_err());

        // Wrong magic number
        let wrong_magic = build_packet_header(9999, 1, 0);
        assert!(parse_connect_response(&wrong_magic).is_err());
        assert!(parse_query_response(&wrong_magic, 0, DbEngine::MySql).is_err());

        // Header claims 100 bytes block but ends immediately
        let mut corrupt_block = build_packet_header(PYRO_TUNNEL_MAGIC, PYRO_TUNNEL_VERSION, 0);
        corrupt_block.push(100); // 100 bytes claimed, but no following bytes
        assert!(parse_connect_response(&corrupt_block).is_err());

        // Random garbage bytes
        let garbage = vec![
            0xFF, 0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xAA, 0xBB, 0xCC,
            0xDD, 0xEE,
        ];
        assert!(parse_connect_response(&garbage).is_err());
        assert!(parse_query_response(&garbage, 0, DbEngine::MySql).is_err());
    }

    #[test]
    fn rejects_remote_http_and_credentials_in_tunnel_urls() {
        assert!(validate_endpoint("http://example.com/pyro_tunnel.php").is_err());
        assert!(validate_endpoint("http://user:password@localhost/pyro_tunnel.php").is_err());
        assert!(validate_endpoint("http://127.0.0.1/pyro_tunnel.php").is_ok());
        assert!(validate_endpoint("https://db.example.com/pyro_tunnel.php").is_ok());
    }

    fn tunnel_config(url: String, timeout_seconds: Option<u64>) -> TunnelClient {
        TunnelClient::new(
            ConnectionConfig {
                engine: Default::default(),
                file_path: None,
                host: "127.0.0.1".into(),
                port: 3306,
                user: "tester".into(),
                password: None,
                credential_id: None,
                database: None,
                tunnel: None,
                tls: None,
                ssh_tunnel: None,
                saved_connection_id: None,
                saved_connection_name: None,
                environment: None,
                read_only: false,
                role: None,
                legacy_charset: None,
            },
            HttpTunnelConfig {
                enabled: true,
                url,
                http_user: None,
                http_password: None,
                auth_token: None,
                tunnel_credential_id: None,
                token_credential_id: None,
                encode_base64: None,
                timeout_seconds,
                max_response_bytes: Some(1024),
            },
        )
        .unwrap()
    }

    async fn mock_http_response(
        status: &str,
        body: Vec<u8>,
        delay: Duration,
    ) -> (String, tokio::task::JoinHandle<String>) {
        mock_http_response_with_headers(status, "", body, delay).await
    }

    async fn mock_http_response_with_headers(
        status: &str,
        extra_headers: &str,
        body: Vec<u8>,
        delay: Duration,
    ) -> (String, tokio::task::JoinHandle<String>) {
        let extra_headers = extra_headers.to_string();
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let address = listener.local_addr().unwrap();
        let status = status.to_string();
        let task = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            loop {
                let mut chunk = [0u8; 2048];
                let read = socket.read(&mut chunk).await.unwrap();
                if read == 0 {
                    break;
                }
                request.extend_from_slice(&chunk[..read]);
                let Some(header_end) = request.windows(4).position(|w| w == b"\r\n\r\n") else {
                    continue;
                };
                let headers = String::from_utf8_lossy(&request[..header_end]).to_ascii_lowercase();
                let body_length = headers
                    .lines()
                    .find_map(|line| line.strip_prefix("content-length:"))
                    .and_then(|value| value.trim().parse::<usize>().ok())
                    .unwrap_or(0);
                if request.len() >= header_end + 4 + body_length {
                    break;
                }
            }
            let captured = String::from_utf8_lossy(&request).to_ascii_lowercase();
            sleep(delay).await;
            let response = format!(
                "HTTP/1.1 {status}\r\n{extra_headers}Content-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = socket.write_all(response.as_bytes()).await;
            let _ = socket.write_all(&body).await;
            captured
        });
        (format!("http://{address}/pyro_tunnel.php"), task)
    }

    #[tokio::test]
    async fn http_status_errors_are_correlated_to_request_id() {
        let (url, server) =
            mock_http_response("401 Unauthorized", Vec::new(), Duration::ZERO).await;
        let client = tunnel_config(url, None);
        let error = client.send_form(&[("actn", "C")]).await.unwrap_err();
        assert!(error.to_string().contains("HTTP 401"));
        assert!(server.await.unwrap().contains("x-request-id: pyro-"));
    }

    #[test]
    fn read_only_sessions_ask_every_engine_for_it() {
        for engine in [
            DbEngine::MySql,
            DbEngine::Sqlite,
            DbEngine::Postgres,
            DbEngine::Oracle,
            DbEngine::Firebird,
            DbEngine::SqlServer,
        ] {
            let mut client = tunnel_config("https://example.invalid/t.php".into(), None);
            client.config.engine = engine;
            let flag = ("readOnly".to_string(), "1".to_string());
            assert!(!client.database_fields(None).contains(&flag), "{engine:?}");
            client.config.read_only = true;
            assert!(client.database_fields(None).contains(&flag), "{engine:?}");
        }
    }

    #[tokio::test]
    async fn test_connection_accepts_a_valid_pyro_tunnel_response() {
        let mut body = build_packet_header(PYRO_TUNNEL_MAGIC, PYRO_TUNNEL_VERSION, 0);
        append_block(&mut body, b"127.0.0.1 via TCP/IP");
        append_block(&mut body, b"10");
        append_block(&mut body, b"MariaDB 11");
        let (url, server) = mock_http_response("200 OK", body, Duration::ZERO).await;
        let client = tunnel_config(url, None);
        let server_info = client.test_connection().await.unwrap();
        assert_eq!(server_info.version, "MariaDB 11");
        assert!(server.await.unwrap().contains("x-request-id: pyro-"));
    }

    #[tokio::test]
    async fn rejects_http_responses_over_the_configured_payload_limit() {
        let (url, server) = mock_http_response("200 OK", vec![b'x'; 2048], Duration::ZERO).await;
        let client = tunnel_config(url, None);
        let error = client.send_form(&[("actn", "C")]).await.unwrap_err();
        assert!(error.to_string().contains("excede el límite"));
        assert!(server.await.unwrap().contains("x-request-id: pyro-"));
    }

    #[tokio::test]
    async fn maps_http_timeouts_to_explicit_tunnel_errors() {
        let (url, server) =
            mock_http_response("200 OK", Vec::new(), Duration::from_millis(1500)).await;
        let client = tunnel_config(url, Some(1));
        let error = client.send_form(&[("actn", "C")]).await.unwrap_err();
        assert!(error.to_string().contains("Tiempo agotado"));
        assert!(server.await.unwrap().contains("x-request-id: pyro-"));
    }

    #[tokio::test]
    async fn sends_honest_user_agent_and_bearer_token() {
        let (url, server) = mock_http_response("200 OK", Vec::new(), Duration::ZERO).await;
        let mut client = tunnel_config(url, None);
        client.tunnel.auth_token = Some("s3cret-token-0123456789".into());
        let _ = client.send_form(&[("actn", "C")]).await;
        let request = server.await.unwrap();
        let expected = format!("user-agent: pyrostudio/{}", env!("CARGO_PKG_VERSION"));
        assert!(
            request.lines().any(|line| line.trim_end() == expected),
            "{request}"
        );
        assert!(!request.contains("mozilla"));
        assert!(request.contains("authorization: bearer s3cret-token-0123456789"));
        assert!(request.contains("x-pyro-token: s3cret-token-0123456789"));
    }

    #[tokio::test]
    async fn unconfigured_tunnel_error_explains_token_setup() {
        let mut body = build_packet_header(PYRO_TUNNEL_MAGIC, PYRO_TUNNEL_VERSION, 215);
        append_block(
            &mut body,
            b"Tunnel is not configured: set PYRO_TUNNEL_TOKEN.",
        );
        let (url, server) =
            mock_http_response("503 Service Unavailable", body, Duration::ZERO).await;
        let client = tunnel_config(url, None);
        let error = client
            .send_form(&[("actn", "C")])
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains("[215]"), "{error}");
        assert!(error.contains("token del túnel"), "{error}");
        server.await.unwrap();
    }

    #[tokio::test]
    async fn invalid_token_error_explains_token_setup() {
        let mut body = build_packet_header(PYRO_TUNNEL_MAGIC, PYRO_TUNNEL_VERSION, 212);
        append_block(&mut body, b"Invalid authentication token.");
        let (url, server) = mock_http_response("401 Unauthorized", body, Duration::ZERO).await;
        let client = tunnel_config(url, None);
        let error = client
            .send_form(&[("actn", "C")])
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains("token del túnel"), "{error}");
        server.await.unwrap();
    }

    #[test]
    fn disallowed_host_hint_shows_allowlist_syntax() {
        let hint = tunnel_error_hint(206);
        assert!(hint.contains("PYRO_TUNNEL_ALLOWED_DB_HOSTS"), "{hint}");
        for example in ["*.", "10.0.0.0/8", "'*'"] {
            assert!(hint.contains(example), "falta {example}: {hint}");
        }
        assert!(hint.contains("169.254"), "{hint}");
    }

    #[test]
    fn tls_required_error_hint_explains_server_setting() {
        let hint = tunnel_error_hint(217);
        assert!(hint.contains("TLS"), "{hint}");
        assert!(hint.contains("PYRO_TUNNEL_DB_TLS"), "{hint}");

        let mut buf = build_packet_header(PYRO_TUNNEL_MAGIC, PYRO_TUNNEL_VERSION, 217);
        append_block(&mut buf, b"The database server does not offer TLS.");
        let error = parse_connect_response(&buf).unwrap_err().to_string();
        assert!(error.contains("[217]"), "{error}");
        assert!(error.contains("PYRO_TUNNEL_DB_TLS"), "{error}");
    }

    fn connect_ok_body() -> Vec<u8> {
        let mut body = build_packet_header(PYRO_TUNNEL_MAGIC, PYRO_TUNNEL_VERSION, 0);
        append_block(&mut body, b"10.0.0.5 via TCP/IP");
        append_block(&mut body, b"10");
        append_block(&mut body, b"MariaDB 11");
        body
    }

    #[tokio::test]
    async fn plaintext_db_hop_to_remote_host_returns_a_warning() {
        let (url, server) = mock_http_response_with_headers(
            "200 OK",
            "X-Pyro-Db-Tls: off\r\n",
            connect_ok_body(),
            Duration::ZERO,
        )
        .await;
        let mut client = tunnel_config(url, None);
        client.config.host = "db.miempresa.com".into();
        let server_info = client.test_connection().await.unwrap();
        assert_eq!(server_info.warnings.len(), 1);
        assert!(server_info.warnings[0].contains("no está cifrada"));
        server.await.unwrap();
    }

    #[tokio::test]
    async fn plaintext_db_hop_to_loopback_or_without_header_has_no_warning() {
        let (url, server) = mock_http_response_with_headers(
            "200 OK",
            "X-Pyro-Db-Tls: off\r\n",
            connect_ok_body(),
            Duration::ZERO,
        )
        .await;
        let client = tunnel_config(url, None);
        assert!(client.test_connection().await.unwrap().warnings.is_empty());
        server.await.unwrap();

        let (url, server) = mock_http_response("200 OK", connect_ok_body(), Duration::ZERO).await;
        let mut client = tunnel_config(url, None);
        client.config.host = "10.0.0.5".into();
        assert!(client.test_connection().await.unwrap().warnings.is_empty());
        server.await.unwrap();
    }

    #[tokio::test]
    async fn disallowed_port_error_names_the_port_variable() {
        let mut body = build_packet_header(PYRO_TUNNEL_MAGIC, PYRO_TUNNEL_VERSION, 218);
        append_block(
            &mut body,
            b"Database port is not in the tunnel port allowlist.",
        );
        let (url, server) = mock_http_response("403 Forbidden", body, Duration::ZERO).await;
        let client = tunnel_config(url, None);
        let error = client
            .send_form(&[("actn", "C")])
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains("[218]"), "{error}");
        assert!(error.contains("PYRO_TUNNEL_ALLOWED_DB_PORTS"), "{error}");
        assert!(error.contains("3306,3307"), "{error}");
        server.await.unwrap();
    }

    #[test]
    fn rate_limited_error_hint_explains_the_wait() {
        let hint = tunnel_error_hint(219);
        assert!(hint.contains("intentos fallidos"), "{hint}");
        assert!(hint.contains("5 minutos"), "{hint}");
    }

    /// `SHOW PROCESSLIST` result followed by a failing `KILL`.
    #[test]
    fn batch_scanner_reports_each_result_as_its_bytes_arrive() {
        let body = result_then_error_body();
        let first_end = 54; // header (10) + result header (28) + field (14) + cell (2)
        let mut scanner = BatchScanner::default();
        let mut completions = Vec::new();
        for len in 1..=body.len() {
            if scanner.advance(&body[..len], len as u64) {
                completions.push((len, scanner.completed()));
            }
        }
        assert_eq!(completions, vec![(first_end, 1), (body.len(), 2)]);
        assert_eq!(scanner.complete_len(), body.len());
        assert_eq!(
            scanner.durations(),
            &[first_end as u64, (body.len() - first_end) as u64]
        );
        // The complete prefix parses as a batch on its own.
        let (results, failure) = parse_query_batch(&body[..first_end], 0, DbEngine::MySql).unwrap();
        assert_eq!(results.len(), 1);
        assert!(failure.is_none());
    }

    #[test]
    fn batch_scanner_stops_at_a_connection_error_header() {
        let mut body = build_packet_header(PYRO_TUNNEL_MAGIC, PYRO_TUNNEL_VERSION, 1045);
        append_block(&mut body, b"Access denied");
        let mut scanner = BatchScanner::default();
        assert!(!scanner.advance(&body, 5));
        assert!(scanner.header_seen());
        assert_eq!(scanner.completed(), 0);
    }

    /// Streams `parts` (with a pause before each) as a body without
    /// Content-Length, announcing the `stream` capability.
    async fn mock_streamed_response(
        parts: Vec<(Duration, Vec<u8>)>,
    ) -> (String, tokio::task::JoinHandle<String>) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let address = listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            loop {
                let mut chunk = [0u8; 4096];
                let read = socket.read(&mut chunk).await.unwrap();
                request.extend_from_slice(&chunk[..read]);
                let text = String::from_utf8_lossy(&request).to_ascii_lowercase();
                if read == 0 || text.contains("stream=1") {
                    break;
                }
            }
            let head = "HTTP/1.1 200 OK\r\nX-Pyro-Tunnel-Caps: stop-on-error,stream\r\nConnection: close\r\n\r\n";
            let _ = socket.write_all(head.as_bytes()).await;
            for (pause, bytes) in parts {
                sleep(pause).await;
                if socket.write_all(&bytes).await.is_err() {
                    break;
                }
                let _ = socket.flush().await;
            }
            String::from_utf8_lossy(&request).to_ascii_lowercase()
        });
        (format!("http://{address}/pyro_tunnel.php"), task)
    }

    fn insert_result(affected: u64, last: bool) -> Vec<u8> {
        let mut bytes = Vec::new();
        append_result_header(&mut bytes, 0, affected, 0, 0, 0);
        append_block(&mut bytes, b"");
        bytes.push(if last { 0x00 } else { 0x01 });
        bytes
    }

    fn streamed_client(url: String) -> TunnelClient {
        let mut client = tunnel_config(url, Some(1));
        client.tunnel.max_response_bytes = Some(1 << 20);
        client.stream_results.store(true, Ordering::Relaxed);
        client
    }

    #[tokio::test]
    async fn streamed_script_timeout_counts_per_statement() {
        // Three statements of ~0.6 s each: 1.8 s in total, over the 1 s limit,
        // but no single statement exceeds it.
        let header = build_packet_header(PYRO_TUNNEL_MAGIC, PYRO_TUNNEL_VERSION, 0);
        let step = Duration::from_millis(600);
        let (url, server) = mock_streamed_response(vec![
            (Duration::ZERO, header),
            (step, insert_result(3, false)),
            (step, insert_result(4, false)),
            (step, insert_result(5, true)),
        ])
        .await;
        let client = streamed_client(url);
        let statements: Vec<String> = ["INSERT 1", "INSERT 2", "INSERT 3"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let result = client
            .execute_script_batch(&statements, None, None, true)
            .await
            .unwrap();
        assert!(result.success, "{:?}", result.error);
        let affected: Vec<u64> = result.statements.iter().map(|s| s.affected_rows).collect();
        assert_eq!(affected, vec![3, 4, 5]);
        assert!(result.statements.iter().all(|s| s.execution_time_ms >= 400));
        assert!(server.await.unwrap().contains("stream=1"));
    }

    #[tokio::test]
    async fn streamed_script_timeout_keeps_the_finished_statements() {
        let header = build_packet_header(PYRO_TUNNEL_MAGIC, PYRO_TUNNEL_VERSION, 0);
        let (url, _server) = mock_streamed_response(vec![
            (Duration::ZERO, header),
            (Duration::ZERO, insert_result(7, false)),
            (Duration::from_secs(5), insert_result(1, true)),
        ])
        .await;
        let client = streamed_client(url);
        let statements: Vec<String> = ["INSERT 1", "INSERT 2"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let result = client
            .execute_script_batch(&statements, None, None, true)
            .await
            .unwrap();
        assert!(!result.success);
        assert_eq!(result.failed_statement_index, Some(1));
        assert_eq!(result.statements[0].affected_rows, 7);
        let error = result.error.unwrap();
        assert!(error.contains("sentencia 2 de 2"), "{error}");
        assert!(error.contains("1 anteriores terminaron"), "{error}");
    }

    fn result_then_error_body() -> Vec<u8> {
        let mut body = build_packet_header(PYRO_TUNNEL_MAGIC, PYRO_TUNNEL_VERSION, 0);
        append_result_header(&mut body, 0, 1, 0, 1, 1);
        append_field(&mut body, b"Id", b"", 8, 0, 21);
        append_block(&mut body, b"42");
        body.push(0x01);
        append_result_header(&mut body, 1094, 0, 0, 0, 0);
        append_block(&mut body, b"Unknown thread id: 3704984");
        body.push(0x00);
        body
    }

    #[test]
    fn streamed_scanner_keeps_counting_after_an_error_packet() {
        // Review of #37: the scanner treated every error as the end of the batch.
        let mut body = build_packet_header(PYRO_TUNNEL_MAGIC, PYRO_TUNNEL_VERSION, 0);
        append_result_header(&mut body, 1146, 0, 0, 0, 0);
        append_block(&mut body, b"missing");
        body.push(0x01);
        append_result_header(&mut body, 0, 3, 0, 0, 0);
        append_block(&mut body, b"");
        body.push(0x00);
        let mut scanner = BatchScanner::default();
        scanner.advance(&body, 5);
        assert_eq!(scanner.completed(), 2);
        assert_eq!(scanner.complete_len(), body.len());
    }

    #[test]
    fn continue_on_error_reports_every_statement() {
        // #37: with `continueOnError` the tunnel answers after an error packet.
        let mut body = build_packet_header(PYRO_TUNNEL_MAGIC, PYRO_TUNNEL_VERSION, 0);
        append_result_header(&mut body, 0, 1, 0, 0, 0);
        append_block(&mut body, b"");
        body.push(0x01);
        append_result_header(&mut body, 1146, 0, 0, 0, 0);
        append_block(&mut body, b"Table 'x' doesn't exist");
        body.push(0x01);
        append_result_header(&mut body, 0, 2, 0, 0, 0);
        append_block(&mut body, b"");
        body.push(0x00);

        let outcomes = parse_query_outcomes(&body, 1, DbEngine::MySql).unwrap();
        assert_eq!(outcomes.len(), 3);
        assert!(outcomes[1].is_err());
        assert_eq!(outcomes[2].as_ref().unwrap().affected_rows, 2);

        let statements: Vec<String> = ["UPDATE a", "UPDATE x", "UPDATE b"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let script = script_result(&statements, outcomes, None, Instant::now());
        assert_eq!(script.statements.len(), 3);
        assert_eq!(script.failed_statement_index, Some(1));
        assert!(!script.success);
        assert_eq!(script.statements[2].affected_rows, 2);

        // The single-query parser still stops at the first error.
        let (results, failure) = parse_query_batch(&body, 1, DbEngine::MySql).unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(failure.unwrap().errno, 1146);

        let mut form = Vec::new();
        push_continue_on_error(&mut form, true);
        assert!(form.is_empty());
        push_continue_on_error(&mut form, false);
        assert_eq!(form, vec![("continueOnError".to_string(), "1".to_string())]);
    }

    fn ok_result(columns: &[&str], affected_rows: u64) -> QueryExecutionResult {
        QueryExecutionResult {
            columns: columns.iter().map(|c| c.to_string()).collect(),
            rows: vec![],
            affected_rows,
            execution_time_ms: 1,
            message: String::new(),
            warning: None,
        }
    }

    fn failure() -> Option<QueryFailure> {
        Some(QueryFailure {
            errno: 1094,
            message: "Unknown thread id: 3704984".into(),
        })
    }

    #[test]
    fn batch_parser_keeps_results_before_the_failing_query() {
        let (results, failure) =
            parse_query_batch(&result_then_error_body(), 3, DbEngine::MySql).unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].rows[0][0], serde_json::json!(42));
        assert_eq!(failure.unwrap().errno, 1094);
        assert!(parse_query_response(&result_then_error_body(), 3, DbEngine::MySql).is_err());
    }

    #[test]
    fn script_keeps_first_result_set_and_reports_later_failure() {
        let merged = merge_script_results(vec![ok_result(&["Id"], 1)], failure(), 5).unwrap();
        assert_eq!(merged.columns, vec!["Id"]);
        let warning = merged.warning.unwrap();
        assert!(warning.contains("1094") && warning.contains("Unknown thread id"));

        let clean = merge_script_results(vec![ok_result(&["Id"], 1), ok_result(&[], 0)], None, 5);
        assert!(clean.unwrap().warning.is_none());
    }

    #[test]
    fn script_without_leading_result_set_fails_or_sums_affected_rows() {
        let err = merge_script_results(vec![ok_result(&[], 2)], failure(), 5).unwrap_err();
        assert!(err.to_string().contains("1094"));

        let merged =
            merge_script_results(vec![ok_result(&[], 2), ok_result(&[], 3)], None, 5).unwrap();
        assert_eq!(merged.affected_rows, 5);
        assert!(merged.columns.is_empty());
        assert!(merged.message.contains("2 sentencias"));
    }

    #[test]
    fn script_split_drops_comment_only_chunks() {
        let statements = split_script(
            "show processlist; -- nota\n; kill 3704984;\n-- fin",
            DbEngine::MySql,
        );
        assert_eq!(statements, vec!["show processlist", "kill 3704984"]);
        assert_eq!(split_script("SELECT 'a;b'", DbEngine::MySql).len(), 1);
    }

    fn count_sent_queries(request: &str) -> usize {
        request.matches("q%5b%5d=").count()
    }

    #[tokio::test]
    async fn tunnel_caps_header_enables_script_splitting() {
        let (url, server) = mock_http_response_with_headers(
            "200 OK",
            "X-Pyro-Tunnel-Caps: stop-on-error\r\n",
            connect_ok_body(),
            Duration::ZERO,
        )
        .await;
        let client = tunnel_config(url, None);
        client.test_connection().await.unwrap();
        server.await.unwrap();
        assert!(client.stop_on_error.load(Ordering::Relaxed));
        assert!(client.clone().stop_on_error.load(Ordering::Relaxed));

        let (url, server) = mock_http_response("200 OK", connect_ok_body(), Duration::ZERO).await;
        let client = tunnel_config(url, None);
        client.test_connection().await.unwrap();
        server.await.unwrap();
        assert!(!client.stop_on_error.load(Ordering::Relaxed));
    }

    #[tokio::test]
    async fn script_goes_as_a_query_list_only_with_stop_on_error() {
        let script = "show processlist;\nkill 3704984;";

        let (url, server) =
            mock_http_response("200 OK", result_then_error_body(), Duration::ZERO).await;
        let client = tunnel_config(url, None);
        client.stop_on_error.store(true, Ordering::Relaxed);
        let result = client.execute_query(script, None).await.unwrap();
        assert_eq!(result.rows.len(), 1);
        assert!(result.warning.unwrap().contains("Unknown thread id"));
        assert_eq!(count_sent_queries(&server.await.unwrap()), 2);

        let (url, server) =
            mock_http_response("200 OK", result_then_error_body(), Duration::ZERO).await;
        let client = tunnel_config(url, None);
        let _ = client.execute_query(script, None).await;
        assert_eq!(count_sent_queries(&server.await.unwrap()), 1);
    }
}
