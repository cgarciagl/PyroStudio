//! Reproducible performance benchmarks and regression threshold guards (Audit Phase 5).
//!
//! Run with `-- --nocapture` to print the measured baseline metrics:
//! ```bash
//! cargo test --manifest-path src-tauri/Cargo.toml db::perf_benchmarks -- --nocapture
//! ```

use futures_util::StreamExt;
use std::time::Instant;

use super::backend::{DatabaseBackend, RowStreamItem, TunnelBackend};
use super::engine::DbEngine;
use super::models::{ConnectionConfig, HttpTunnelConfig};
use super::sqlite::connect::{create_database_file, open_backend};
use super::transfer::{
    run_transfer, TableTransferItem, TableTransferMode, TransferOptions, TransferRequest,
};

fn php_has_sqlite3() -> bool {
    std::process::Command::new("php")
        .args(["-r", "exit(class_exists('SQLite3') ? 0 : 1);"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

async fn populate_benchmark_table(backend: &dyn DatabaseBackend, rows: usize) {
    backend
        .execute_query(
            "CREATE TABLE bench_orders (
                id INTEGER PRIMARY KEY,
                customer TEXT NOT NULL,
                status TEXT NOT NULL,
                amount REAL NOT NULL,
                notes TEXT
            );",
            None,
        )
        .await
        .unwrap();

    // Insert in batches of 500 for fast deterministic setup
    let mut i = 1usize;
    while i <= rows {
        let end = (i + 499).min(rows);
        let mut values = Vec::with_capacity(end - i + 1);
        for id in i..=end {
            values.push(format!(
                "({id}, 'Customer {id}', 'completed', {:.2}, 'Benchmark payload row #{id}')",
                (id as f64) * 1.25
            ));
        }
        let sql = format!(
            "INSERT INTO bench_orders (id, customer, status, amount, notes) VALUES {};",
            values.join(",")
        );
        backend.execute_query(&sql, None).await.unwrap();
        i = end + 1;
    }
}

#[tokio::test]
async fn bench_sqlite_streaming_10k_rows() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("bench_stream.sqlite");
    create_database_file(db_path.to_str().unwrap())
        .await
        .unwrap();
    let (backend, _) = open_backend(db_path.to_str().unwrap(), false)
        .await
        .unwrap();

    const ROWS: usize = 10_000;
    populate_benchmark_table(&backend, ROWS).await;

    let start = Instant::now();
    let mut stream = backend
        .stream_rows(
            "SELECT id, customer, status, amount, notes FROM bench_orders ORDER BY id",
            None,
        )
        .await
        .unwrap();

    let mut ttfr_ms: Option<u128> = None;
    let mut count = 0usize;
    while let Some(item) = stream.next().await {
        let item = item.unwrap();
        if matches!(item, RowStreamItem::Row(_)) {
            if ttfr_ms.is_none() {
                ttfr_ms = Some(start.elapsed().as_millis());
            }
            count += 1;
        }
    }
    let elapsed_ms = start.elapsed().as_millis();
    let rows_per_sec = if elapsed_ms > 0 {
        (count as u128 * 1000) / elapsed_ms
    } else {
        count as u128
    };

    println!(
        "[BENCH] sqlite_stream_10k: os={}, rows={count}, ttfr_ms={}, total_ms={elapsed_ms}, rows_per_sec={rows_per_sec}",
        std::env::consts::OS,
        ttfr_ms.unwrap_or(0)
    );

    assert_eq!(count, ROWS);
    // Tight regression threshold (~10x Linux debug baseline of ~194ms)
    assert!(
        elapsed_ms < 2_500,
        "streaming 10k SQLite rows regressed past 2.5s threshold: {elapsed_ms}ms"
    );

    backend.close().await;
}

#[tokio::test]
async fn bench_direct_vs_tunnel_transfer() {
    let dir = tempfile::tempdir().unwrap();
    let src_path = dir.path().join("bench_src.sqlite");
    let direct_tgt_path = dir.path().join("bench_direct_tgt.sqlite");
    create_database_file(src_path.to_str().unwrap())
        .await
        .unwrap();
    create_database_file(direct_tgt_path.to_str().unwrap())
        .await
        .unwrap();

    let (src, _) = open_backend(src_path.to_str().unwrap(), false)
        .await
        .unwrap();
    let (direct_tgt, _) = open_backend(direct_tgt_path.to_str().unwrap(), false)
        .await
        .unwrap();

    const ROWS: usize = 2_000;
    populate_benchmark_table(&src, ROWS).await;

    let req = TransferRequest {
        transfer_id: "bench-direct".into(),
        source_connection: None,
        source_database: "main".into(),
        target_connection: None,
        target_database: "main".into(),
        tables: vec![TableTransferItem {
            name: "bench_orders".into(),
            mode: TableTransferMode::StructureAndData,
        }],
        views: vec![],
        routines: vec![],
        triggers: vec![],
        events: vec![],
        options: TransferOptions {
            batch_size: 500,
            verify_after_transfer: true,
            ..Default::default()
        },
    };

    let start_direct = Instant::now();
    let direct_res = run_transfer(&src, &direct_tgt, &req).await.unwrap();
    let direct_ms = start_direct.elapsed().as_millis();
    assert_eq!(direct_res.failed, 0);
    assert_eq!(direct_res.verification_status, "verified");
    println!(
        "[BENCH] transfer_sqlite_direct_2k: os={}, rows={}, total_ms={direct_ms}, rows_per_sec={}",
        std::env::consts::OS,
        direct_res.total_rows_transferred,
        (direct_res.total_rows_transferred as u128 * 1000) / direct_ms.max(1)
    );
    assert!(
        direct_ms < 3_000,
        "direct transfer 2k rows regressed past 3s threshold: {direct_ms}ms"
    );

    // Compare against HTTP tunnel transfer only when PHP with SQLite3 extension is installed
    if php_has_sqlite3() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").ok();
        let tunnel_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .map(|p| p.join("tunnel"));

        if let (Some(listener), Some(tunnel_dir)) = (listener, tunnel_dir) {
            let port = listener.local_addr().unwrap().port();
            drop(listener);
            let token = "bench-tunnel-token-0123456789abcdef";
            if let Ok(mut child) = std::process::Command::new("php")
                .arg("-S")
                .arg(format!("127.0.0.1:{port}"))
                .arg("-t")
                .arg(&tunnel_dir)
                .env("PYRO_TUNNEL_TOKEN", token)
                .env("PYRO_TUNNEL_RATE_LIMIT", "off")
                .env("PYRO_TUNNEL_SQLITE_DIR", dir.path())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
            {
                for _ in 0..50 {
                    if tokio::net::TcpStream::connect(("127.0.0.1", port))
                        .await
                        .is_ok()
                    {
                        break;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                }

                let tunnel_tgt_path = dir.path().join("bench_tunnel_tgt.sqlite");
                create_database_file(tunnel_tgt_path.to_str().unwrap())
                    .await
                    .unwrap();

                let cfg = ConnectionConfig {
                    engine: DbEngine::Sqlite,
                    file_path: Some(tunnel_tgt_path.to_str().unwrap().into()),
                    host: String::new(),
                    port: 0,
                    user: String::new(),
                    password: None,
                    credential_id: None,
                    database: Some("main".into()),
                    tunnel: None,
                    tls: None,
                    ssh_tunnel: None,
                    saved_connection_id: None,
                    saved_connection_name: None,
                    environment: None,
                    read_only: false,
                    role: None,
                    legacy_charset: None,
                };
                let tunnel_cfg = HttpTunnelConfig {
                    enabled: true,
                    url: format!("http://127.0.0.1:{port}/pyro_tunnel_sqlite.php"),
                    http_user: None,
                    http_password: None,
                    auth_token: Some(token.into()),
                    tunnel_credential_id: None,
                    token_credential_id: None,
                    encode_base64: Some(true),
                    timeout_seconds: Some(30),
                    max_response_bytes: None,
                };
                let client = super::tunnel::TunnelClient::new(cfg, tunnel_cfg).unwrap();
                let tunnel_tgt = TunnelBackend::new(client);

                let start_tunnel = Instant::now();
                let tunnel_res = run_transfer(&src, &tunnel_tgt, &req).await.unwrap();
                let tunnel_ms = start_tunnel.elapsed().as_millis();
                assert_eq!(tunnel_res.failed, 0);
                assert_eq!(tunnel_res.verification_status, "verified");
                println!(
                    "[BENCH] transfer_sqlite_http_tunnel_2k: os={}, rows={}, total_ms={tunnel_ms}, rows_per_sec={}",
                    std::env::consts::OS,
                    tunnel_res.total_rows_transferred,
                    (tunnel_res.total_rows_transferred as u128 * 1000) / tunnel_ms.max(1)
                );
                assert!(
                    tunnel_ms < 5_000,
                    "HTTP tunnel transfer 2k rows regressed past 5s threshold: {tunnel_ms}ms"
                );

                let _ = child.kill();
                let _ = child.wait();
            }
        }
    } else {
        eprintln!(
            "PHP SQLite3 extension unavailable: skipping HTTP tunnel portion of bench_direct_vs_tunnel_transfer"
        );
    }

    src.close().await;
    direct_tgt.close().await;
}

#[tokio::test]
async fn bench_mysql_streaming_2k() {
    let Ok(url_str) = std::env::var("PYRO_TEST_MYSQL_URL") else {
        eprintln!("PYRO_TEST_MYSQL_URL not set: skipping MySQL/MariaDB streaming benchmark");
        return;
    };
    let pool = sqlx::mysql::MySqlPoolOptions::new()
        .max_connections(4)
        .connect(&url_str)
        .await
        .expect("connect to PYRO_TEST_MYSQL_URL");
    let backend = super::mysql::DirectBackend::new(pool);

    let db = "pyro_bench_db";
    backend
        .execute_query(&format!("CREATE DATABASE IF NOT EXISTS `{db}`"), None)
        .await
        .unwrap();
    backend
        .execute_query(&format!("DROP TABLE IF EXISTS `{db}`.`bench_orders`"), None)
        .await
        .unwrap();
    backend
        .execute_query(
            &format!(
                "CREATE TABLE `{db}`.`bench_orders` (id INT PRIMARY KEY, customer VARCHAR(64), amount DOUBLE)"
            ),
            None,
        )
        .await
        .unwrap();

    const ROWS: usize = 2_000;
    for chunk_start in (1..=ROWS).step_by(500) {
        let chunk_end = (chunk_start + 499).min(ROWS);
        let vals: Vec<String> = (chunk_start..=chunk_end)
            .map(|id| format!("({id}, 'Customer {id}', {:.2})", id as f64 * 1.25))
            .collect();
        backend
            .execute_query(
                &format!(
                    "INSERT INTO `{db}`.`bench_orders` (id, customer, amount) VALUES {}",
                    vals.join(",")
                ),
                Some(db),
            )
            .await
            .unwrap();
    }

    let start = Instant::now();
    let mut stream = backend
        .stream_rows(
            &format!("SELECT id, customer, amount FROM `{db}`.`bench_orders` ORDER BY id"),
            Some(db),
        )
        .await
        .unwrap();
    let mut ttfr_ms = None;
    let mut count = 0usize;
    while let Some(item) = stream.next().await {
        if matches!(item.unwrap(), RowStreamItem::Row(_)) {
            if ttfr_ms.is_none() {
                ttfr_ms = Some(start.elapsed().as_millis());
            }
            count += 1;
        }
    }
    let elapsed_ms = start.elapsed().as_millis();
    println!(
        "[BENCH] mysql_stream_2k: os={}, rows={count}, ttfr_ms={}, total_ms={elapsed_ms}, rows_per_sec={}",
        std::env::consts::OS,
        ttfr_ms.unwrap_or(0),
        (count as u128 * 1000) / elapsed_ms.max(1)
    );
    assert_eq!(count, ROWS);
    assert!(
        elapsed_ms < 5_000,
        "MySQL 2k stream regressed: {elapsed_ms}ms"
    );

    let _ = backend
        .execute_query(&format!("DROP DATABASE IF EXISTS `{db}`"), None)
        .await;
    backend.close().await;
}

#[tokio::test]
async fn bench_postgres_streaming_2k() {
    let Ok(url_str) = std::env::var("PYRO_TEST_PG_URL") else {
        eprintln!("PYRO_TEST_PG_URL not set: skipping PostgreSQL streaming benchmark");
        return;
    };
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(4)
        .connect(&url_str)
        .await
        .expect("connect to PYRO_TEST_PG_URL");
    let backend = super::postgres::PostgresBackend::new(pool);

    let schema = "pyro_bench_schema";
    backend
        .execute_query(&format!("CREATE SCHEMA IF NOT EXISTS \"{schema}\""), None)
        .await
        .unwrap();
    backend
        .execute_query(
            &format!("DROP TABLE IF EXISTS \"{schema}\".\"bench_orders\""),
            None,
        )
        .await
        .unwrap();
    backend
        .execute_query(
            &format!(
                "CREATE TABLE \"{schema}\".\"bench_orders\" (id INT PRIMARY KEY, customer TEXT, amount DOUBLE PRECISION)"
            ),
            None,
        )
        .await
        .unwrap();
    backend
        .execute_query(
            &format!(
                "INSERT INTO \"{schema}\".\"bench_orders\" (id, customer, amount) SELECT g, 'Customer ' || g, g * 1.25 FROM generate_series(1, 2000) g"
            ),
            Some(schema),
        )
        .await
        .unwrap();

    let start = Instant::now();
    let mut stream = backend
        .stream_rows(
            &format!("SELECT id, customer, amount FROM \"{schema}\".\"bench_orders\" ORDER BY id"),
            Some(schema),
        )
        .await
        .unwrap();
    let mut ttfr_ms = None;
    let mut count = 0usize;
    while let Some(item) = stream.next().await {
        if matches!(item.unwrap(), RowStreamItem::Row(_)) {
            if ttfr_ms.is_none() {
                ttfr_ms = Some(start.elapsed().as_millis());
            }
            count += 1;
        }
    }
    let elapsed_ms = start.elapsed().as_millis();
    println!(
        "[BENCH] postgres_stream_2k: os={}, rows={count}, ttfr_ms={}, total_ms={elapsed_ms}, rows_per_sec={}",
        std::env::consts::OS,
        ttfr_ms.unwrap_or(0),
        (count as u128 * 1000) / elapsed_ms.max(1)
    );
    assert_eq!(count, 2_000);
    assert!(
        elapsed_ms < 5_000,
        "PostgreSQL 2k stream regressed: {elapsed_ms}ms"
    );

    let _ = backend
        .execute_query(&format!("DROP SCHEMA IF EXISTS \"{schema}\" CASCADE"), None)
        .await;
    backend.close().await;
}

#[tokio::test]
async fn bench_oracle_streaming_2k() {
    let Ok(url_str) = std::env::var("PYRO_TEST_ORACLE_URL") else {
        eprintln!("PYRO_TEST_ORACLE_URL not set: skipping Oracle streaming benchmark");
        return;
    };
    let (creds, host_svc) = url_str
        .split_once('@')
        .expect("PYRO_TEST_ORACLE_URL must be user/pass@host:port/service");
    let (user, pass) = creds.split_once('/').unwrap_or((creds, ""));
    let config = ConnectionConfig {
        engine: DbEngine::Oracle,
        file_path: None,
        host: host_svc.into(),
        port: 1521,
        user: user.into(),
        password: Some(pass.into()),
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
    };
    let (backend, info) = super::oracle::connect::open_backend(&config)
        .await
        .expect("connect to PYRO_TEST_ORACLE_URL");
    let schema = info
        .current_database
        .unwrap_or_else(|| user.to_ascii_uppercase());

    let table = "PYRO_BENCH_ORDERS";
    let _ = backend
        .execute_query(
            &format!("DROP TABLE \"{schema}\".\"{table}\" PURGE"),
            Some(&schema),
        )
        .await;
    backend
        .execute_query(
            &format!(
                "CREATE TABLE \"{schema}\".\"{table}\" (\"id\" NUMBER(10) PRIMARY KEY, \"customer\" VARCHAR2(64), \"amount\" NUMBER(12,2))"
            ),
            Some(&schema),
        )
        .await
        .unwrap();
    backend
        .execute_query(
            &format!(
                "INSERT INTO \"{schema}\".\"{table}\" (\"id\", \"customer\", \"amount\") SELECT LEVEL, 'Customer ' || LEVEL, LEVEL * 1.25 FROM dual CONNECT BY LEVEL <= 2000"
            ),
            Some(&schema),
        )
        .await
        .unwrap();

    let start = Instant::now();
    let mut stream = backend
        .stream_rows(
            &format!("SELECT \"id\", \"customer\", \"amount\" FROM \"{schema}\".\"{table}\" ORDER BY \"id\""),
            Some(&schema),
        )
        .await
        .unwrap();
    let mut ttfr_ms = None;
    let mut count = 0usize;
    while let Some(item) = stream.next().await {
        if matches!(item.unwrap(), RowStreamItem::Row(_)) {
            if ttfr_ms.is_none() {
                ttfr_ms = Some(start.elapsed().as_millis());
            }
            count += 1;
        }
    }
    let elapsed_ms = start.elapsed().as_millis();
    println!(
        "[BENCH] oracle_stream_2k: os={}, rows={count}, ttfr_ms={}, total_ms={elapsed_ms}, rows_per_sec={}",
        std::env::consts::OS,
        ttfr_ms.unwrap_or(0),
        (count as u128 * 1000) / elapsed_ms.max(1)
    );
    assert_eq!(count, 2_000);
    assert!(
        elapsed_ms < 8_000,
        "Oracle 2k stream regressed: {elapsed_ms}ms"
    );

    let _ = backend
        .execute_query(
            &format!("DROP TABLE \"{schema}\".\"{table}\" PURGE"),
            Some(&schema),
        )
        .await;
    backend.close().await;
}
