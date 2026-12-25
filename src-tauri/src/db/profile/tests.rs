use super::stats::ProfileKind;
use super::*;
use crate::db::state::{SessionBackend, SessionTransport};

/// Table `t` with `rows` rows, keys `step` apart, over a real SQLite file.
async fn sqlite_table(ddl: &str, fill: &str) -> (tempfile::TempDir, SessionBackend) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("p.sqlite3");
    let options = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(&path)
        .create_if_missing(true);
    let pool = sqlx::SqlitePool::connect_with(options).await.unwrap();
    sqlx::raw_sql(ddl).execute(&pool).await.unwrap();
    sqlx::raw_sql(fill).execute(&pool).await.unwrap();
    let backend =
        crate::db::sqlite::backend::SqliteBackend::new(pool, path.to_string_lossy().to_string());
    (
        dir,
        SessionBackend::new(SessionTransport::Sqlite(backend), false, "test".into()),
    )
}

fn series(rows: u32, select: &str) -> String {
    format!(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {rows}) \
         INSERT INTO t SELECT {select} FROM n"
    )
}

fn request(full: bool) -> TableProfileRequest {
    TableProfileRequest {
        operation_id: "test".into(),
        database: "main".into(),
        table: "t".into(),
        full,
    }
}

#[tokio::test]
async fn small_tables_are_read_whole() {
    let (_dir, backend) = sqlite_table(
        "CREATE TABLE t (id INTEGER PRIMARY KEY, total REAL, foto BLOB, fecha TEXT)",
        &series(
            500,
            "i, i * 1.5, CASE WHEN i % 5 = 0 THEN x'00ff' END, '2026-01-01'",
        ),
    )
    .await;
    let profile = profile_table(&backend, &request(false), |_| {})
        .await
        .unwrap();
    assert_eq!((profile.scope, profile.rows), (ProfileScope::Full, 500));
    let kinds: Vec<ProfileKind> = profile.columns.iter().map(|c| c.kind).collect();
    use ProfileKind::*;
    assert_eq!(kinds, [Number, Number, Other, Date]);
    assert_eq!(profile.columns[2].nulls, 400);
}

#[tokio::test]
async fn large_tables_are_sampled_from_everywhere() {
    let (_dir, backend) = sqlite_table(
        "CREATE TABLE t (id INTEGER PRIMARY KEY, half INTEGER)",
        &series(200_000, "i, i > 100000"),
    )
    .await;
    let profile = profile_table(&backend, &request(false), |_| {})
        .await
        .unwrap();
    assert_eq!(
        (profile.scope, profile.rows),
        (ProfileScope::Sample, 50_000)
    );
    let half = profile.columns[1].mean.unwrap();
    assert!((half - 0.5).abs() < 0.05, "{half}");

    let progress = std::sync::atomic::AtomicU64::new(0);
    let full = profile_table(&backend, &request(true), |p| {
        progress.store(p.rows, std::sync::atomic::Ordering::Relaxed);
    })
    .await
    .unwrap();
    assert_eq!((full.scope, full.rows), (ProfileScope::Full, 200_000));
    assert_eq!(progress.into_inner(), 200_000);
}

#[tokio::test]
async fn sparse_keys_and_tables_without_one_still_work() {
    // 60,000 rows whose keys leave most blocks empty.
    let (_dir, backend) = sqlite_table(
        "CREATE TABLE t (id INTEGER PRIMARY KEY, v INTEGER)",
        &series(
            60_000,
            "CASE WHEN i < 60000 THEN i ELSE 9000000000000 END, i",
        ),
    )
    .await;
    let profile = profile_table(&backend, &request(false), |_| {})
        .await
        .unwrap();
    assert_ne!(profile.scope, ProfileScope::Full);
    assert!(profile.rows >= 1_000);

    let (_dir, backend) = sqlite_table("CREATE TABLE t (v INTEGER)", &series(60_000, "i")).await;
    let profile = profile_table(&backend, &request(false), |_| {})
        .await
        .unwrap();
    assert_eq!(
        (profile.scope, profile.rows),
        (ProfileScope::FirstRows, 50_000)
    );
}

#[tokio::test]
async fn chart_rows_read_only_the_chosen_columns() {
    let (_dir, backend) = sqlite_table(
        "CREATE TABLE t (id INTEGER PRIMARY KEY, a REAL, b TEXT)",
        &series(3, "i, i / 2.0, 'x' || i"),
    )
    .await;
    let mut chart = ChartRowsRequest {
        operation_id: "c".into(),
        database: "main".into(),
        table: "t".into(),
        columns: vec!["b".into(), "a".into()],
    };
    let rows = chart_rows(&backend, &chart).await.unwrap();
    assert_eq!(rows.rows[0], [Value::from("x1"), Value::from(0.5)]);
    chart.columns = vec!["nope".into()];
    assert!(chart_rows(&backend, &chart).await.is_err());
}

#[tokio::test]
async fn an_operation_can_be_cancelled_by_its_id() {
    let work = cancellable("op-1", async {
        tokio::time::sleep(std::time::Duration::from_secs(30)).await;
        Ok(())
    });
    let stop = async {
        tokio::task::yield_now().await;
        while !cancel("op-1") {
            tokio::task::yield_now().await;
        }
    };
    let (result, ()) = tokio::join!(work, stop);
    assert!(result.is_err());
    assert!(!cancel("op-1"));
}

#[tokio::test]
async fn the_timeline_adds_up_every_row_by_day() {
    let (_dir, backend) = sqlite_table(
        "CREATE TABLE t (id INTEGER PRIMARY KEY, fecha TEXT, total REAL)",
        "INSERT INTO t VALUES (1, '2026-01-02 08:00:00', 10), (2, '2026-01-02 23:59:59', NULL), \
         (3, '2026-01-01', 2.5), (4, NULL, 99), (5, 'nunca', 99)",
    )
    .await;
    let mut request = timeline::TimelineRequest {
        operation_id: "test".into(),
        database: "main".into(),
        table: "t".into(),
        date_column: "fecha".into(),
        value_column: Some("total".into()),
    };
    let result = timeline::timeline(&backend, &request).await.unwrap();
    let day = |day: &str, rows, values, sum| timeline::TimelineDay {
        day: day.into(),
        rows,
        values,
        sum,
    };
    assert_eq!(
        result.days,
        [day("2026-01-01", 1, 1, 2.5), day("2026-01-02", 2, 1, 10.0)]
    );
    assert!(!result.truncated);

    request.value_column = None;
    let result = timeline::timeline(&backend, &request).await.unwrap();
    assert_eq!(result.days[1], day("2026-01-02", 2, 0, 0.0));
    request.date_column = "otra".into();
    assert!(timeline::timeline(&backend, &request).await.is_err());
}
