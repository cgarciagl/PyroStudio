use super::commands::{incoming, ImportRequest};
use super::*;
use crate::db::backend::{ExportCell, RowStreamItem};
use futures_util::{stream, StreamExt};
use serde_json::json;
use tempfile::TempDir;

fn analysis() -> (TempDir, LocalAnalysis) {
    let folder = tempfile::tempdir().unwrap();
    let analysis = LocalAnalysis::new(folder.path().join("cache"));
    (folder, analysis)
}

fn write(folder: &TempDir, name: &str, bytes: &[u8]) -> PathBuf {
    let path = folder.path().join(name);
    std::fs::write(&path, bytes).unwrap();
    path
}

fn text(value: &str) -> ExportCell {
    ExportCell::Text {
        value: value.into(),
        autosize: true,
    }
}

fn rows(columns: &[&str], rows: Vec<Vec<ExportCell>>) -> RowStream {
    let columns = RowStreamItem::Columns(columns.iter().map(|c| c.to_string()).collect());
    let items = std::iter::once(columns)
        .chain(rows.into_iter().map(RowStreamItem::Row))
        .map(Ok);
    stream::iter(items.collect::<Vec<_>>()).boxed()
}

fn origin(kind: SourceKind) -> Origin {
    Origin {
        kind,
        taken_at: 1,
        rows: None,
        file: None,
        as_text: false,
        connection: Some("Tienda".into()),
        connection_key: Some("k".into()),
        engine: Some(DbEngine::MySql),
        database: Some("shop".into()),
        table: Some("t".into()),
        query: None,
        columns: Vec::new(),
        filter: None,
        zero_dates: Vec::new(),
    }
}

/// Imports outside the runtime thread, as the commands do.
async fn import(
    analysis: &Arc<LocalAnalysis>,
    name: &str,
    replace: bool,
    stream: RowStream,
    declared: &[(&str, &str)],
) -> Result<String, String> {
    let analysis = Arc::clone(analysis);
    let runtime = tokio::runtime::Handle::current();
    let name = name.to_string();
    let incoming = Incoming {
        rows: stream,
        engine: DbEngine::MySql,
        declared: declared
            .iter()
            .map(|(column, kind)| (column.to_string(), kind.to_string()))
            .collect(),
    };
    tokio::task::spawn_blocking(move || {
        analysis.import(
            &name,
            replace,
            incoming,
            origin(SourceKind::Table),
            &runtime,
            &|_| {},
        )
    })
    .await
    .unwrap()
}

fn types(analysis: &LocalAnalysis, source: &str) -> Vec<(String, String)> {
    let state = analysis.state().unwrap();
    state
        .sources
        .iter()
        .find(|s| s.name == source)
        .unwrap_or_else(|| panic!("no source {source}: {state:?}"))
        .columns
        .iter()
        .map(|c| (c.name.clone(), c.data_type.clone()))
        .collect()
}

#[test]
fn reads_csv_files_with_their_types() {
    let (folder, analysis) = analysis();
    let csv = write(
        &folder,
        "Ventas 2026 ñ.csv",
        "id,cp,total,fecha\n1,01000,10.50,2026-01-31\n2,64000,3.25,2026-02-01\n".as_bytes(),
    );
    let names = analysis.add_files(&[csv], false).unwrap();
    assert_eq!(names, ["Ventas_2026_ñ"]);
    let result = analysis
        .query("SELECT cp, total, fecha FROM Ventas_2026_ñ ORDER BY id;")
        .unwrap();
    // The postal code keeps its zero.
    assert_eq!(
        result.rows[0],
        [json!("01000"), json!("10.50"), json!("2026-01-31")]
    );
    let source = &analysis.state().unwrap().sources[0];
    assert!(source.live);
    assert_eq!(source.origin.as_ref().unwrap().kind, SourceKind::File);
}

#[test]
fn adds_amounts_exactly() {
    let (folder, analysis) = analysis();
    let csv = write(
        &folder,
        "a.csv",
        b"n,x,e,v\n0.1,1.5,1e3,1.5\n0.2,,2.5,\n-10,2.25,1,1234567890123456.5\n",
    );
    analysis.add_files(&[csv], false).unwrap();
    let kinds: Vec<String> = types(&analysis, "a").into_iter().map(|t| t.1).collect();
    // Exponents and numbers too long for it stay as they were.
    assert_eq!(
        kinds,
        ["DECIMAL(18,1)", "DECIMAL(18,2)", "DOUBLE", "DOUBLE"]
    );
    let total = analysis.query("SELECT sum(n) FROM a").unwrap();
    assert_eq!(total.rows, [[json!("-9.7")]]);
}

#[test]
fn an_export_without_extension_is_parquet_and_replaces_nothing() {
    let folder = tempfile::tempdir().unwrap();
    let name = folder.path().join("resultado");
    let first = super::commands::with_extension(&name);
    assert_eq!(first, folder.path().join("resultado.parquet"));
    std::fs::write(&first, b"x").unwrap();
    let second = super::commands::with_extension(&name);
    assert_eq!(second, folder.path().join("resultado (2).parquet"));
    assert_eq!(super::commands::with_extension(&first), first);
}

#[test]
fn reads_files_saved_by_excel_on_windows() {
    let (folder, analysis) = analysis();
    let latin = write(&folder, "a.csv", b"nombre;precio\r\nMu\xF1oz \x80;5\r\n");
    let mut utf16 = vec![0xFF, 0xFE];
    utf16.extend(
        "nombre\tn\r\nPeña\t1\r\n"
            .encode_utf16()
            .flat_map(u16::to_le_bytes),
    );
    let utf16 = write(&folder, "b.tsv", &utf16);
    analysis.add_files(&[latin, utf16], false).unwrap();
    let result = analysis
        .query("SELECT a.nombre, b.nombre FROM a, b")
        .unwrap();
    assert_eq!(result.rows, [[json!("Muñoz €"), json!("Peña")]]);
}

#[test]
fn reads_parquet_json_and_gzip() {
    let (folder, analysis) = analysis();
    let parquet = folder.path().join("ventas.parquet");
    analysis
        .export(
            "SELECT 1.50::DECIMAL(10,2) AS total, DATE '2026-01-02' AS dia",
            &parquet,
        )
        .unwrap();
    let json = write(
        &folder,
        "c.jsonl",
        b"{\"a\": 1, \"b\": [1, 2]}\n{\"a\": 2, \"b\": []}\n",
    );
    let gz = folder.path().join("d.csv.gz");
    let mut out = flate2::write::GzEncoder::new(
        std::fs::File::create(&gz).unwrap(),
        flate2::Compression::fast(),
    );
    std::io::Write::write_all(&mut out, b"x,y\n007,1\n").unwrap();
    out.finish().unwrap();
    let names = analysis.add_files(&[parquet, json, gz], false).unwrap();
    assert_eq!(names, ["ventas", "c", "d"]);
    assert_eq!(types(&analysis, "ventas")[0].1, "DECIMAL(10,2)");
    let result = analysis
        .query("SELECT total, dia, a, b, x FROM ventas, c, d ORDER BY a")
        .unwrap();
    assert_eq!(
        result.rows[0],
        [
            json!("1.50"),
            json!("2026-01-02"),
            json!(1),
            json!("[1, 2]"),
            json!("007")
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn keeps_the_values_and_types_of_a_table() {
    let (_folder, analysis) = analysis();
    let analysis = Arc::new(analysis);
    let stream = rows(
        &["id", "monto", "alta", "activo", "nota", "doc", "Nota"],
        vec![
            vec![
                ExportCell::Number(1.0),
                text("12345678901234.5678"),
                text("2026-01-31 10:20:30"),
                ExportCell::Number(1.0),
                text("007"),
                text("{\"a\": 1}"),
                ExportCell::Blank,
            ],
            vec![
                text("9223372036854775807"),
                text("-0.5000"),
                text("0000-00-00 00:00:00"),
                ExportCell::Number(0.0),
                text("2026-01-01"),
                ExportCell::Blank,
                text("x"),
            ],
        ],
    );
    let declared = [
        ("id", "bigint(20)"),
        ("monto", "decimal(20,4)"),
        ("alta", "datetime"),
        ("activo", "tinyint(1)"),
        ("nota", "varchar(20)"),
        ("doc", "json"),
    ];
    let name = import(&analysis, "pedidos", false, stream, &declared)
        .await
        .unwrap();
    assert_eq!(name, "pedidos");
    let kinds: Vec<String> = types(&analysis, "pedidos")
        .into_iter()
        .map(|t| t.1)
        .collect();
    assert_eq!(
        kinds,
        [
            "BIGINT",
            "DECIMAL(18,4)",
            "TIMESTAMP",
            "BOOLEAN",
            "VARCHAR",
            "JSON",
            "VARCHAR"
        ]
    );
    let result = analysis.query("SELECT * FROM pedidos ORDER BY id").unwrap();
    assert_eq!(result.rows[0][1], json!("12345678901234.5678"));
    assert_eq!(result.rows[0][4], json!("007"));
    assert_eq!(result.rows[1][0], json!("9223372036854775807"));
    assert_eq!(result.rows[1][2], json!(null));
    assert_eq!(result.columns[6], "Nota_2");
    let state = analysis.state().unwrap();
    let origin = state.sources[0].origin.as_ref().unwrap();
    assert_eq!(origin.rows, Some(2));
    assert_eq!(origin.zero_dates, ["alta"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_value_that_does_not_fit_leaves_the_column_as_text() {
    let (_folder, analysis) = analysis();
    let analysis = Arc::new(analysis);
    let stream = rows(
        &["d", "t"],
        vec![
            vec![text("2026-02-30"), text("30:00:00")],
            vec![text("2026-02-03"), text("10:00:00")],
        ],
    );
    import(
        &analysis,
        "raro",
        false,
        stream,
        &[("d", "date"), ("t", "time")],
    )
    .await
    .unwrap();
    let kinds: Vec<String> = types(&analysis, "raro").into_iter().map(|t| t.1).collect();
    assert_eq!(kinds, ["VARCHAR", "VARCHAR"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn infers_the_types_of_a_query() {
    let (_folder, analysis) = analysis();
    let analysis = Arc::new(analysis);
    let stream = rows(
        &["n", "f", "dia", "monto", "codigo", "version", "vacia"],
        vec![
            vec![
                ExportCell::Number(1.0),
                ExportCell::Number(0.1),
                text("2026-01-02"),
                text("10.50"),
                text("123"),
                text("1.10"),
                ExportCell::Blank,
            ],
            vec![
                ExportCell::Number(2.0),
                ExportCell::Number(3.0),
                text("2026-01-03"),
                text("200.00"),
                text("456"),
                text("1.9"),
                ExportCell::Blank,
            ],
        ],
    );
    import(&analysis, "q", false, stream, &[]).await.unwrap();
    let kinds: Vec<String> = types(&analysis, "q").into_iter().map(|t| t.1).collect();
    assert_eq!(
        kinds,
        [
            "BIGINT",
            "DOUBLE",
            "DATE",
            "DECIMAL(5,2)",
            "VARCHAR",
            "VARCHAR",
            "VARCHAR"
        ]
    );
}

#[test]
fn the_sql_cannot_leave_the_analysis() {
    let (folder, analysis) = analysis();
    let csv = write(&folder, "a.csv", b"x\n1\n");
    let secret = write(&folder, "secret.csv", b"x\n1\n");
    analysis
        .add_files(std::slice::from_ref(&csv), false)
        .unwrap();
    let other = |sql: String| analysis.query(&sql).unwrap_err();
    other(format!("SELECT * FROM {}", path_literal(&secret)));
    other(format!(
        "SELECT * FROM read_text({})",
        path_literal(&secret)
    ));
    // The picked file could be overwritten: these never get to DuckDB.
    for sql in [
        format!("COPY (SELECT 1) TO {}", path_literal(&csv)),
        format!(
            "/* a /* b */ */ -- c\n COPY (SELECT 1) TO {}",
            path_literal(&csv)
        ),
        format!("EXPLAIN ANALYZE COPY (SELECT 1) TO {}", path_literal(&csv)),
        "SET enable_external_access = true".into(),
        "INSTALL httpfs".into(),
        "ATTACH 'x.db'".into(),
    ] {
        let error = other(sql.clone());
        assert!(
            crate::i18n::is_message(&error, "localAnalysis.notAllowed"),
            "{sql}: {error}"
        );
    }
    assert_eq!(std::fs::read(&csv).unwrap(), b"x\n1\n");
}

#[test]
fn limits_the_rows_and_keeps_repeated_names() {
    let (_folder, analysis) = analysis();
    let result = analysis
        .query("CREATE TABLE n AS FROM range(6000) t(i); SELECT i, i FROM n ORDER BY i DESC -- fin")
        .unwrap();
    assert_eq!(result.columns, ["i", "i"]);
    assert_eq!(result.rows.len(), 5000);
    assert_eq!(result.rows[0], [json!(5999), json!(5999)]);
    let error = analysis.query("SELECT 1,\n nope FROM n").unwrap_err();
    assert!(error.contains("LINE 2"), "{error}");
}

#[test]
fn shows_every_kind_of_value() {
    let (_folder, analysis) = analysis();
    let result = analysis
        .query(
            "SELECT 0.1::FLOAT, 'NaN'::DOUBLE, 170141183460469231731687303715884105727::HUGEINT, \
             TIME '10:20:30.5', TIMESTAMP '1969-12-31 23:59:59.25', INTERVAL '1 month 2 days', \
             {'a': 1, 'b': [NULL, 'x']}, MAP {'k': 2}, '\\xFF'::BLOB, true, NULL",
        )
        .unwrap();
    assert_eq!(
        result.rows[0],
        [
            json!(0.1),
            json!("NaN"),
            json!("170141183460469231731687303715884105727"),
            json!("10:20:30.500"),
            json!("1969-12-31 23:59:59.250"),
            json!("1 mon 2 d"),
            json!("{a: 1, b: [NULL, x]}"),
            json!("{k: 2}"),
            json!("0xFF"),
            json!(true),
            json!(null)
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_local_copy_holds_everything_and_can_be_refreshed() {
    let (folder, analysis) = analysis();
    let analysis = Arc::new(analysis);
    let csv = write(&folder, "zonas.csv", b"id,zona\n1,Norte\n");
    analysis
        .add_files(std::slice::from_ref(&csv), false)
        .unwrap();
    let one = || rows(&["id"], vec![vec![ExportCell::Number(1.0)]]);
    import(&analysis, "clientes", false, one(), &[("id", "int")])
        .await
        .unwrap();
    let copy = folder.path().join("mi copia ñ.duckdb");
    analysis.save(&copy).unwrap();
    assert!(!folder.path().join("mi copia ñ.duckdb.partial").exists());

    // The copy does not need the file it came from.
    std::fs::remove_file(&csv).unwrap();
    analysis.close().unwrap();
    analysis.open_copy(&copy).unwrap();
    let joined = "SELECT zona FROM zonas JOIN clientes USING (id)";
    assert_eq!(analysis.query(joined).unwrap().rows, [[json!("Norte")]]);
    let state = analysis.state().unwrap();
    assert_eq!(state.path.as_deref(), copy.to_str());
    assert!(state.sources.iter().all(|s| !s.live && s.origin.is_some()));
    assert!(analysis.save(&copy).is_err());

    // Refreshing replaces the rows; a failed one leaves them.
    let two = rows(
        &["id"],
        vec![vec![ExportCell::Number(1.0)], vec![ExportCell::Number(2.0)]],
    );
    import(&analysis, "clientes", true, two, &[("id", "int")])
        .await
        .unwrap();
    let broken = stream::iter(vec![
        Ok(RowStreamItem::Columns(vec!["id".into()])),
        Err(crate::db::backend::EngineError::new("cut")),
    ])
    .boxed();
    import(&analysis, "clientes", true, broken, &[])
        .await
        .unwrap_err();
    let count = analysis.query("SELECT count(*) FROM clientes").unwrap();
    assert_eq!(count.rows, [[json!(2)]]);

    let csv = write(&folder, "zonas.csv", b"id,zona\n1,Sur\n");
    analysis.refresh_file("zonas", &csv).unwrap();
    assert_eq!(analysis.query(joined).unwrap().rows, [[json!("Sur")]]);
    // A damaged file does not take away the rows that the copy had.
    let damaged = write(&folder, "zonas.parquet", b"PAR1 this is not parquet");
    analysis.refresh_file("zonas", &damaged).unwrap_err();
    analysis
        .refresh_file("zonas", &folder.path().join("missing.csv"))
        .unwrap_err();
    assert_eq!(analysis.query(joined).unwrap().rows, [[json!("Sur")]]);

    // The saved copy is usable on its own, and nothing private is left behind.
    analysis.close().unwrap();
    assert!(copy.exists());
    assert!(!folder
        .path()
        .join("cache")
        .join(std::process::id().to_string())
        .exists());
}

#[test]
fn a_file_that_is_not_a_copy_does_not_lose_the_analysis() {
    let (folder, analysis) = analysis();
    analysis.query("CREATE TABLE a AS SELECT 1 AS x").unwrap();
    let other = write(
        &folder,
        "otro.duckdb",
        b"this is not a database at all, only text",
    );
    analysis.open_copy(&other).unwrap_err();
    analysis
        .open_copy(&folder.path().join("missing.duckdb"))
        .unwrap_err();
    assert!(!folder.path().join("missing.duckdb").exists());
    assert_eq!(analysis.query("FROM a").unwrap().rows, [[json!(1)]]);
}

#[test]
fn exports_the_whole_result() {
    let (folder, analysis) = analysis();
    let csv = folder.path().join("salida.csv");
    let rows = analysis
        .export("SELECT i, 'ñ' AS t FROM range(7000) r(i)", &csv)
        .unwrap();
    assert_eq!(rows, 7000);
    let text = std::fs::read_to_string(&csv).unwrap();
    assert!(text.starts_with("\u{feff}i,t\n0,ñ\n"), "{}", &text[..20]);
    assert_eq!(text.lines().count(), 7001);
    assert!(analysis.export("SELECT 1; SELECT 2", &csv).is_err());
    assert!(analysis.export("CREATE TABLE x (i INT)", &csv).is_err());
}

#[test]
fn a_running_query_can_be_cancelled() {
    let (_folder, analysis) = analysis();
    let analysis = Arc::new(analysis);
    let running = {
        let analysis = Arc::clone(&analysis);
        std::thread::spawn(move || {
            analysis.query("SELECT count(*) FROM range(10000000) a(i), range(1000000) b(j) WHERE (i * j) % 7 = 3")
        })
    };
    std::thread::sleep(std::time::Duration::from_millis(500));
    let busy = analysis.query("SELECT 1").unwrap_err();
    assert!(crate::i18n::is_message(&busy, "localAnalysis.busy"));
    analysis.cancellation.request();
    let error = running.join().unwrap().unwrap_err();
    assert!(
        crate::i18n::is_message(&error, "localAnalysis.cancelled"),
        "{error}"
    );
    assert_eq!(analysis.query("SELECT 1").unwrap().rows, [[json!(1)]]);
}

#[test]
fn erases_what_a_previous_run_left() {
    let (folder, analysis) = analysis();
    let orphan = folder.path().join("cache").join("orphan");
    std::fs::create_dir_all(&orphan).unwrap();
    drop(Connection::open(orphan.join(DATABASE_FILE)).unwrap());
    analysis.query("CREATE TABLE a AS SELECT 1 AS x").unwrap();
    analysis.clean_orphans();
    assert!(!orphan.exists());
    assert!(analysis.query("FROM a").is_ok());
}

/// Table of a live server, for the engines whose address is in the environment:
/// the values that are easy to lose must arrive as they are.
async fn check_server(
    session: crate::db::state::ActiveSession,
    database: &str,
    table: &str,
    amount: &str,
) {
    let (folder, analysis) = analysis();
    let analysis = Arc::new(analysis);
    let runtime = tokio::runtime::Handle::current();
    for filter in [None, Some("id > 1".to_string())] {
        let request = ImportRequest {
            name: "vivo".into(),
            database: database.into(),
            table: Some(table.into()),
            columns: Vec::new(),
            filter: filter.clone(),
            query: None,
        };
        let incoming = incoming(&request, &session).await.unwrap();
        let (analysis, runtime) = (Arc::clone(&analysis), runtime.clone());
        tokio::task::spawn_blocking(move || {
            analysis.import(
                "vivo",
                true,
                incoming,
                origin(SourceKind::Table),
                &runtime,
                &|_| {},
            )
        })
        .await
        .unwrap()
        .unwrap();
    }
    println!("{:?}", types(&analysis, "vivo"));
    let result = analysis.query("SELECT * FROM vivo ORDER BY id").unwrap();
    println!("{:?}", result.rows);
    assert_eq!(result.rows.len(), 1, "the filter leaves one row");
    assert_eq!(result.rows[0][1], json!(amount));
    assert_eq!(result.rows[0][2], json!("2026-01-31 10:20:30"));
    assert_eq!(result.rows[0][3], json!("Muñoz"));
    let kinds: Vec<String> = types(&analysis, "vivo").into_iter().map(|t| t.1).collect();
    assert!(
        kinds[0] == "BIGINT" && kinds[1].starts_with("DECIMAL"),
        "{kinds:?}"
    );
    assert!(kinds[2].starts_with("TIMESTAMP"), "{kinds:?}");

    // The export of the app writes the same types.
    let target = folder.path().join("vivo.parquet");
    let state = crate::db::DbState::new();
    *state.session.write().await = Some(session);
    let export = crate::excel::ExportRequest {
        database: database.into(),
        table: table.into(),
        file_path: Some(target.to_string_lossy().to_string()),
        query: None,
        csv_part_rows: None,
        masking: None,
    };
    let summary = crate::excel::exporter::export_to_excel(export, &state, None, None)
        .await
        .unwrap();
    assert_eq!(summary.total_rows, 2);
    analysis.add_files(&[target], false).unwrap();
    let exported: Vec<String> = types(&analysis, "vivo_2")
        .into_iter()
        .map(|t| t.1)
        .collect();
    assert_eq!(exported[1], kinds[1]);
}

fn empty_file(path: &Path) {
    std::fs::File::create(path).unwrap();
}

/// `PYRO_TEST_ANALYSIS_<ENGINE>` holds a `ConnectionConfig` in JSON.
#[tokio::test(flavor = "multi_thread")]
async fn brings_tables_from_live_servers() {
    let sqlite = tempfile::tempdir().unwrap();
    empty_file(&sqlite.path().join("a.db"));
    let moment = |engine: DbEngine| match engine {
        DbEngine::Oracle | DbEngine::Firebird => "TIMESTAMP '2026-01-31 10:20:30'",
        _ => "'2026-01-31 10:20:30'",
    };
    for (variable, database, kinds) in [
        (
            "MYSQL",
            "duckprobe",
            ["BIGINT", "DECIMAL(20,4)", "DATETIME", "VARCHAR(20)"],
        ),
        (
            "POSTGRES",
            "public",
            ["BIGINT", "NUMERIC(20,4)", "TIMESTAMP", "VARCHAR(20)"],
        ),
        (
            "SQLSERVER",
            "dbo",
            ["BIGINT", "DECIMAL(20,4)", "DATETIME2(0)", "NVARCHAR(20)"],
        ),
        (
            "ORACLE",
            "",
            [
                "NUMBER(18)",
                "NUMBER(20,4)",
                "TIMESTAMP(0)",
                "VARCHAR2(20 CHAR)",
            ],
        ),
        (
            "FIREBIRD",
            "",
            ["BIGINT", "DECIMAL(20,4)", "TIMESTAMP", "VARCHAR(20)"],
        ),
        (
            "SQLITE",
            "main",
            ["INTEGER", "DECIMAL(20,4)", "DATETIME", "TEXT"],
        ),
    ] {
        let text = match std::env::var(format!("PYRO_TEST_ANALYSIS_{variable}")) {
            Ok(text) => text,
            Err(_) if variable == "SQLITE" => {
                json!({"engine": "sqlite", "file_path": sqlite.path().join("a.db")}).to_string()
            }
            Err(_) => {
                eprintln!("PYRO_TEST_ANALYSIS_{variable} is not set: skipped");
                continue;
            }
        };
        println!("== {variable}");
        let config: ConnectionConfig = serde_json::from_str(&text).unwrap();
        let engine = config.engine;
        let session = crate::db::connection::create_standalone_session(config)
            .await
            .unwrap();
        let schema = if database.is_empty() {
            session.config.user.to_uppercase()
        } else {
            database.to_string()
        };
        let backend = &session.backend;
        use crate::db::backend::DatabaseBackend;
        let _ = backend
            .execute_query("DROP TABLE analisis", Some(&schema))
            .await;
        // With a key and without one: they are read in different ways.
        for key in [" PRIMARY KEY", ""] {
            let create = format!(
                "CREATE TABLE analisis (id {} NOT NULL{key}, monto {}, alta {}, nombre {})",
                kinds[0], kinds[1], kinds[2], kinds[3]
            );
            backend.execute_query(&create, Some(&schema)).await.unwrap();
            // SQLite keeps the amount as a float.
            let amount = if engine == DbEngine::Sqlite {
                "1234.5678"
            } else {
                "12345678901234.5678"
            };
            for id in 1..=2 {
                let insert = format!(
                    "INSERT INTO analisis VALUES ({id}, {amount}, {}, 'Muñoz')",
                    moment(engine)
                );
                backend.execute_query(&insert, Some(&schema)).await.unwrap();
            }
            let table = if matches!(engine, DbEngine::Oracle | DbEngine::Firebird) {
                "ANALISIS"
            } else {
                "analisis"
            };
            check_server(session.clone(), &schema, table, amount).await;
            backend
                .execute_query("DROP TABLE analisis", Some(&schema))
                .await
                .unwrap();
        }
    }
}
