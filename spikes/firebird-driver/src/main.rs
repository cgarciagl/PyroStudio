//! Fase 0 de docs/FIREBIRD_PLAN.md: prueba de drivers de Firebird en Rust puro.
//!
//! Variables:
//! - `PYRO_TEST_FB_HOST` (localhost), `PYRO_TEST_FB_PORT` (3050)
//! - `PYRO_TEST_FB_DB` (/var/lib/firebird/data/pyro.fdb), usuario `pyro` / `PyroPass1`
//! - `PYRO_TEST_FB_LEGACY_DB` (opcional): base con charset WIN1252 y la tabla
//!   CLIENTES que crea `setup.sql`.
//!
//! Cada prueba imprime OK / FALLA con el detalle. El proceso termina con error
//! si falla alguna prueba de rsfbclient (el candidato principal).

use std::time::{Duration, Instant};

use rsfbclient::{prelude::*, Charset, FbError, Row, SimpleConnection, SqlType};

struct Cfg {
    host: String,
    port: u16,
    db: String,
    legacy_db: Option<String>,
    user: String,
    pass: String,
}

fn cfg() -> Cfg {
    let env = |k: &str, d: &str| std::env::var(k).unwrap_or_else(|_| d.to_string());
    Cfg {
        host: env("PYRO_TEST_FB_HOST", "localhost"),
        port: env("PYRO_TEST_FB_PORT", "3050").parse().unwrap(),
        db: env("PYRO_TEST_FB_DB", "/var/lib/firebird/data/pyro.fdb"),
        legacy_db: std::env::var("PYRO_TEST_FB_LEGACY_DB").ok(),
        user: env("PYRO_TEST_FB_USER", "pyro"),
        pass: env("PYRO_TEST_FB_PASS", "PyroPass1"),
    }
}

fn connect(c: &Cfg, db: &str) -> Result<SimpleConnection, FbError> {
    Ok(rsfbclient::builder_pure_rust()
        .host(c.host.as_str())
        .port(c.port)
        .db_name(db)
        .user(c.user.as_str())
        .pass(c.pass.as_str())
        .charset(rsfbclient::charset::UTF_8)
        .connect()?
        .into())
}

/// Lo que haría la rejilla: cualquier valor como texto.
fn cell_text(v: &SqlType) -> String {
    match v {
        SqlType::Null => "NULL".into(),
        SqlType::Text(s) => s.clone(),
        SqlType::TextBlob(s) => s.clone(),
        SqlType::Integer(i) => i.to_string(),
        SqlType::Int128(i) => i.to_string(),
        SqlType::Floating(f) => f.to_string(),
        SqlType::Decimal(d) => d.to_string(),
        SqlType::Timestamp(t) => t.to_string(),
        SqlType::Binary(b) | SqlType::Octets(b) => {
            let hex: String = b.iter().take(16).map(|x| format!("{x:02X}")).collect();
            format!(
                "0x{hex}{} ({} bytes)",
                if b.len() > 16 { "…" } else { "" },
                b.len()
            )
        }
        SqlType::Boolean(b) => b.to_string(),
        SqlType::Array(_) => "<ARRAY>".into(),
        SqlType::BlobRef(_) => "<BLOB>".into(),
        SqlType::ZonedTimestamp(z) => format!("{z:?}"),
    }
}

fn row_text(r: &Row) -> Vec<String> {
    r.cols
        .iter()
        .map(|c| format!("{}={}", c.name, cell_text(&c.value)))
        .collect()
}

fn err_text(e: &FbError) -> String {
    match e {
        FbError::Sql {
            msg,
            code,
            diagnostics,
        } => format!(
            "sqlcode {code}, gds {:?}, sqlstate {:?}: {}",
            diagnostics.gds_codes,
            diagnostics.sql_state,
            msg.replace('\n', " | ")
        ),
        other => other.to_string(),
    }
}

struct Report {
    fails: Vec<String>,
}

impl Report {
    fn check(&mut self, name: &str, r: Result<String, FbError>) {
        match r {
            Ok(detail) => println!("  OK    {name}: {detail}"),
            Err(e) => {
                println!("  FALLA {name}: {}", err_text(&e));
                self.fails.push(name.to_string());
            }
        }
    }
}

fn drop_if_exists(conn: &mut SimpleConnection, kind: &str, name: &str) {
    let _ = conn.execute(&format!("DROP {kind} {name}"), ());
}

fn rsfbclient_suite(c: &Cfg, rep: &mut Report) {
    println!(
        "\n== rsfbclient {} (pure_rust) contra {}:{}",
        "0.30.0", c.host, c.port
    );

    // 12. Base heredada WIN1252 con una columna CHARACTER SET NONE.
    if let Some(legacy) = &c.legacy_db {
        rep.check("charset WIN1252 y NONE", (|| {
            let mut cl = connect(c, legacy)?;
            // WIN1252: el servidor translitera a UTF8.
            let r: Option<Row> = cl.query_first("SELECT NOMBRE FROM CLIENTES", ())?;
            let win = row_text(&r.ok_or("sin fila")?).join(", ");
            // Mitigación: pedirla como OCTETS y decodificar en Rust (WIN1252 → UTF-8).
            let r: Option<(Vec<u8>,)> = cl.query_first(
                "SELECT CAST(NOTA AS VARCHAR(40) CHARACTER SET OCTETS) FROM CLIENTES",
                (),
            )?;
            let bytes = r.ok_or("sin fila")?.0;
            // NONE: llegan los bytes crudos; tal cual la consulta entera falla.
            let raw = cl
                .query_first::<_, Row>("SELECT NOTA FROM CLIENTES", ())
                .err()
                .map(|e| err_text(&e))
                .unwrap_or_else(|| "funciona".into());
            let alive = cl
                .query_first::<_, (i32,)>("SELECT 1 FROM RDB$DATABASE", ())
                .map(|_| "sí".to_string())
                .unwrap_or_else(|e| format!("NO ({})", err_text(&e)));
            let decoded: String = bytes.iter().map(|&b| char::from(b)).collect(); // Latin-1 ≈ WIN1252
            Ok(format!(
                "WIN1252 → {win}; NONE como OCTETS → {decoded:?}; NONE directo → {raw}; conexión viva después: {alive}"
            ))
        })());
    }

    let t = Instant::now();
    let mut conn = match connect(c, &c.db) {
        Ok(conn) => {
            println!("  OK    conexión: {:?}", t.elapsed());
            conn
        }
        Err(e) => {
            println!("  FALLA conexión: {}", err_text(&e));
            rep.fails.push("conexión".into());
            return;
        }
    };

    // 1. Versión, autenticación y cifrado del canal (WireCrypt = Required en el servidor).
    rep.check(
        "versión, auth y WireCrypt",
        (|| {
            let r: Option<Row> = conn.query_first(
                "SELECT rdb$get_context('SYSTEM','ENGINE_VERSION'), a.MON$AUTH_METHOD, \
             a.MON$WIRE_ENCRYPTED, a.MON$WIRE_CRYPT_PLUGIN, a.MON$REMOTE_PROTOCOL, \
             (SELECT MON$SQL_DIALECT FROM MON$DATABASE) \
             FROM MON$ATTACHMENTS a WHERE a.MON$ATTACHMENT_ID = CURRENT_CONNECTION",
                (),
            )?;
            Ok(row_text(&r.ok_or("sin fila")?).join(", "))
        })(),
    );

    // 2. Tipos como texto.
    drop_if_exists(&mut conn, "TABLE", "T_TIPOS");
    rep.check(
        "tipos como texto",
        (|| {
            conn.execute(
                "CREATE TABLE T_TIPOS (ID INTEGER GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY, \
             SI SMALLINT, BI BIGINT, I128 INT128, N18 NUMERIC(18,4), N38 NUMERIC(38,6), \
             DF16 DECFLOAT(16), DF34 DECFLOAT(34), FL FLOAT, DP DOUBLE PRECISION, \
             D DATE, TM TIME, TS TIMESTAMP, TMZ TIME WITH TIME ZONE, TSZ TIMESTAMP WITH TIME ZONE, \
             CH CHAR(6), VC VARCHAR(40), OCT CHAR(4) CHARACTER SET OCTETS, B BOOLEAN, \
             BT BLOB SUB_TYPE TEXT, BB BLOB SUB_TYPE BINARY)",
                (),
            )?;
            conn.execute(
            "INSERT INTO T_TIPOS (SI, BI, I128, N18, N38, DF16, DF34, FL, DP, D, TM, TS, TMZ, TSZ, \
             CH, VC, OCT, B, BT, BB) VALUES (-7, 9223372036854775807, \
             170141183460469231731687303715884105727, 12345678901234.5678, \
             12345678901234567890123456789012.123456, 1234567890.123456, \
             1234567890123456789012345678.901234, 1.5, 3.141592653589793, \
             DATE '2026-12-11', TIME '13:45:10.1234', TIMESTAMP '2026-12-11 13:45:10.1234', \
             TIME '13:45:10 America/Mexico_City', TIMESTAMP '2026-12-11 13:45:10 -06:00', \
             'ab', 'Ñandú 🚀 café', x'DEADBEEF', TRUE, 'texto largo ñ', x'00FF10')",
            (),
        )?;
            let r: Option<Row> = conn.query_first("SELECT * FROM T_TIPOS", ())?;
            let r = r.ok_or("sin fila")?;
            let types: Vec<String> = r
                .cols
                .iter()
                .map(|c| format!("{}:{}", c.name, c.raw_type))
                .collect();
            Ok(format!(
                "\n          {}\n          tipos crudos {}",
                row_text(&r).join("\n          "),
                types.join(" ")
            ))
        })(),
    );

    // 2b. BLOB grande (2 MB) y subtipo distinto de 0/1.
    rep.check(
        "BLOB de 2 MB",
        (|| {
            let big: Vec<u8> = (0..2_000_000u32).map(|i| (i % 251) as u8).collect();
            conn.execute("UPDATE T_TIPOS SET BB = ?", (big.clone(),))?;
            let r: Option<(Vec<u8>,)> = conn.query_first("SELECT BB FROM T_TIPOS", ())?;
            let got = r.ok_or("sin fila")?.0;
            if got != big {
                return Err(format!("leídos {} bytes distintos", got.len()).into());
            }
            Ok(format!("{} bytes ida y vuelta", got.len()))
        })(),
    );
    rep.check(
        "BLOB SUB_TYPE 2 (BLR)",
        (|| {
            let direct = conn
                .query_first::<_, Row>(
                    "SELECT FIRST 1 RDB$VIEW_BLR FROM RDB$RELATIONS WHERE RDB$VIEW_BLR IS NOT NULL",
                    (),
                )
                .err()
                .map(|e| err_text(&e))
                .unwrap_or_else(|| "funciona".into());
            let cast: Option<(Vec<u8>,)> = conn.query_first(
                "SELECT FIRST 1 CAST(RDB$VIEW_BLR AS BLOB SUB_TYPE BINARY) FROM RDB$RELATIONS \
             WHERE RDB$VIEW_BLR IS NOT NULL",
                (),
            )?;
            Ok(format!(
                "directo → {direct}; con CAST → {:?} bytes",
                cast.map(|b| b.0.len())
            ))
        })(),
    );

    // 3. Streaming: 200 000 filas.
    drop_if_exists(&mut conn, "TABLE", "T_BIG");
    rep.check("streaming 200 000 filas", (|| {
        conn.execute("CREATE TABLE T_BIG (ID INTEGER NOT NULL PRIMARY KEY, TXT VARCHAR(50))", ())?;
        let t = Instant::now();
        conn.execute(
            "EXECUTE BLOCK AS DECLARE i INTEGER = 0; BEGIN \
             WHILE (i < 200000) DO BEGIN INSERT INTO T_BIG VALUES (:i, 'fila ' || :i); i = i + 1; END END",
            (),
        )?;
        let ins = t.elapsed();
        let t = Instant::now();
        let mut n = 0usize;
        let mut first = None;
        for row in conn.query_iter::<_, Row>("SELECT ID, TXT FROM T_BIG", ())? {
            row?;
            if first.is_none() {
                first = Some(t.elapsed());
            }
            n += 1;
        }
        Ok(format!("{n} filas en {:?} (primera a {:?}); insertar {ins:?}", t.elapsed(), first.unwrap_or_default()))
    })());
    rep.check(
        "paginación OFFSET/FETCH",
        (|| {
            let rows: Vec<(i32,)> = conn.query(
                "SELECT ID FROM T_BIG ORDER BY ID OFFSET 1000 ROWS FETCH NEXT 3 ROWS ONLY",
                (),
            )?;
            Ok(format!("{rows:?}"))
        })(),
    );

    // 4. Errores y conexión viva.
    rep.check(
        "error de sintaxis con posición",
        (|| {
            let e = conn
                .execute("SELEC * FROM T_BIG", ())
                .err()
                .ok_or("no falló")?;
            let e2 = conn
                .execute("SELECT NOEXISTE FROM T_BIG", ())
                .err()
                .ok_or("no falló")?;
            let alive: Option<(i32,)> = conn.query_first("SELECT 1 FROM RDB$DATABASE", ())?;
            Ok(format!(
                "\n          {}\n          {}\n          sigue viva: {}",
                err_text(&e),
                err_text(&e2),
                alive.is_some()
            ))
        })(),
    );

    // 5. PSQL: procedimiento con ';' dentro, selectable, EXECUTE BLOCK y excepción con contexto.
    drop_if_exists(&mut conn, "PROCEDURE", "P_DOBLES");
    drop_if_exists(&mut conn, "EXCEPTION", "E_PYRO");
    rep.check("PSQL", (|| {
        conn.execute(
            "CREATE OR ALTER PROCEDURE P_DOBLES (N INTEGER) RETURNS (I INTEGER, D INTEGER) AS \
             BEGIN I = 1; WHILE (I <= N) DO BEGIN D = I * 2; SUSPEND; I = I + 1; END END",
            (),
        )?;
        let rows: Vec<(i32, i32)> = conn.query("SELECT I, D FROM P_DOBLES(3)", ())?;
        let blk: Option<(i32,)> = conn.query_first(
            "EXECUTE BLOCK RETURNS (X INTEGER) AS BEGIN X = 41; X = X + 1; SUSPEND; END",
            (),
        )?;
        conn.execute("CREATE EXCEPTION E_PYRO 'falla de prueba'", ())?;
        let e = conn
            .execute("EXECUTE BLOCK AS BEGIN EXCEPTION E_PYRO 'mensaje propio'; END", ())
            .err()
            .ok_or("no falló")?;
        let broken = conn
            .execute("CREATE OR ALTER PROCEDURE P_MALO AS BEGIN SELECT X FROM NADA; END", ())
            .err()
            .map(|e| err_text(&e))
            .unwrap_or_else(|| "compiló sin error (!)".into());
        Ok(format!(
            "{rows:?}, bloque {blk:?}\n          excepción: {}\n          procedimiento roto: {broken}",
            err_text(&e)
        ))
    })());

    // 6. Transacciones: rollback de datos y de DDL.
    drop_if_exists(&mut conn, "TABLE", "T_TX");
    rep.check("transacciones y DDL transaccional", (|| {
        conn.begin_transaction()?;
        conn.execute("DELETE FROM T_BIG WHERE ID < 10", ())?;
        conn.rollback()?;
        let n: Option<(i64,)> = conn.query_first("SELECT COUNT(*) FROM T_BIG WHERE ID < 10", ())?;
        conn.begin_transaction()?;
        conn.execute("CREATE TABLE T_TX (A INTEGER)", ())?;
        conn.rollback()?;
        let exists: Option<(i64,)> = conn.query_first(
            "SELECT COUNT(*) FROM RDB$RELATIONS WHERE RDB$RELATION_NAME = 'T_TX'",
            (),
        )?;
        // DDL + DML en la misma transacción: en Firebird la tabla no se puede usar
        // hasta el commit del DDL.
        conn.begin_transaction()?;
        conn.execute("CREATE TABLE T_TX (A INTEGER)", ())?;
        let same_tx = conn.execute("INSERT INTO T_TX VALUES (1)", ()).err().map(|e| err_text(&e));
        conn.rollback()?;
        Ok(format!(
            "filas tras rollback {:?}; tabla tras rollback de DDL {:?}; insertar en tabla recién creada en la misma tx: {}",
            n.map(|x| x.0),
            exists.map(|x| x.0),
            same_tx.unwrap_or_else(|| "funciona".into())
        ))
    })());

    // 7. RDB$DB_KEY como localizador de fila (equivale a ROWID / ctid).
    rep.check(
        "RDB$DB_KEY",
        (|| {
            let r: Option<(Vec<u8>,)> =
                conn.query_first("SELECT RDB$DB_KEY FROM T_BIG WHERE ID = 5", ())?;
            let key = r.ok_or("sin fila")?.0;
            let n = conn.execute(
                "UPDATE T_BIG SET TXT = 'por db_key' WHERE RDB$DB_KEY = ?",
                (key.clone(),),
            )?;
            let t: Option<(String,)> =
                conn.query_first("SELECT TXT FROM T_BIG WHERE ID = 5", ())?;
            Ok(format!(
                "llave {} bytes, {n} fila(s), ahora {:?}",
                key.len(),
                t.map(|x| x.0)
            ))
        })(),
    );

    // 8. Catálogo: columnas de todas las tablas.
    rep.check("catálogo RDB$", (|| {
        let t = Instant::now();
        let rows: Vec<Row> = conn.query(
            "SELECT TRIM(rf.RDB$RELATION_NAME), TRIM(rf.RDB$FIELD_NAME), f.RDB$FIELD_TYPE, \
             f.RDB$FIELD_SUB_TYPE, f.RDB$FIELD_LENGTH, f.RDB$FIELD_PRECISION, f.RDB$FIELD_SCALE, \
             rf.RDB$NULL_FLAG, rf.RDB$DEFAULT_SOURCE, rf.RDB$IDENTITY_TYPE \
             FROM RDB$RELATION_FIELDS rf JOIN RDB$FIELDS f ON f.RDB$FIELD_NAME = rf.RDB$FIELD_SOURCE \
             ORDER BY rf.RDB$RELATION_NAME, rf.RDB$FIELD_POSITION",
            (),
        )?;
        Ok(format!("{} columnas (con sistema) en {:?}", rows.len(), t.elapsed()))
    })());

    // 9. Cancelar una consulta larga sin cerrar la conexión.
    rep.check(
        "cancelar consulta",
        (|| {
            let mut c2 = connect(c, &c.db)?;
            let handle = c2.statement_cancel_handle()?;
            let t = Instant::now();
            let worker = std::thread::spawn(move || {
                let r: Result<Option<(i64,)>, FbError> =
                    c2.query_first("SELECT COUNT(*) FROM T_BIG a, T_BIG b", ());
                (r, c2)
            });
            std::thread::sleep(Duration::from_millis(800));
            let requested = handle.request()?;
            let (r, mut c2) = worker.join().map_err(|_| "hilo con pánico")?;
            handle.revoke();
            let after: Option<(i32,)> = c2.query_first("SELECT 1 FROM RDB$DATABASE", ())?;
            Ok(format!(
                "pedido {requested}, resultado {} a {:?}; conexión sigue: {}",
                match r {
                    Ok(v) => format!("terminó {v:?}"),
                    Err(e) => err_text(&e),
                },
                t.elapsed(),
                after.is_some()
            ))
        })(),
    );

    // 9b. Límite por sentencia (Firebird 4+).
    rep.check(
        "SET STATEMENT TIMEOUT",
        (|| {
            let mut c3 = connect(c, &c.db)?;
            c3.execute("SET STATEMENT TIMEOUT 500 MILLISECOND", ())?;
            let t = Instant::now();
            let r: Result<Option<(i64,)>, FbError> =
                c3.query_first("SELECT COUNT(*) FROM T_BIG a, T_BIG b", ());
            let after: Option<(i32,)> = c3.query_first("SELECT 1 FROM RDB$DATABASE", ())?;
            Ok(format!(
                "{} a {:?}; conexión sigue: {}",
                match r {
                    Ok(v) => format!("terminó {v:?}"),
                    Err(e) => err_text(&e),
                },
                t.elapsed(),
                after.is_some()
            ))
        })(),
    );

    // 10. Varias conexiones a la vez, cada una en su hilo (Send).
    rep.check(
        "4 conexiones en paralelo",
        (|| {
            let mut hs = vec![];
            for i in 0..4 {
                let mut ci = connect(c, &c.db)?;
                hs.push(std::thread::spawn(move || -> Result<i64, FbError> {
                    let r: Option<(i64,)> =
                        ci.query_first("SELECT COUNT(*) FROM T_BIG WHERE MOD(ID, 4) = ?", (i,))?;
                    Ok(r.map(|x| x.0).unwrap_or(-1))
                }));
            }
            let mut total = 0;
            for h in hs {
                total += h.join().map_err(|_| "hilo con pánico")??;
            }
            Ok(format!("suma {total}"))
        })(),
    );

    // 11. Plan de ejecución: el driver no expone isc_info_sql_get_plan.
    rep.check(
        "plan de ejecución",
        (|| {
            let sql = "SELECT TXT FROM T_BIG WHERE ID = 5";
            let plan = conn.statement_plan(sql, false)?;
            Ok(format!(
                "{:?}\n          {}",
                plan.plan,
                plan.explained
                    .unwrap_or_default()
                    .replace('\n', "\n          ")
            ))
        })(),
    );

    drop(conn);
}

fn firebirust_suite(c: &Cfg) {
    use firebirust::Connection;
    println!("\n== firebirust 0.6.4 (comparación)");
    let url = format!(
        "firebird://{}:{}@{}:{}{}",
        c.user, c.pass, c.host, c.port, c.db
    );
    let t = Instant::now();
    let mut conn = match Connection::connect_url(&url) {
        Ok(conn) => {
            println!("  OK    conexión: {:?}", t.elapsed());
            conn
        }
        Err(e) => {
            println!("  FALLA conexión: {e:?}");
            return;
        }
    };

    let probe = |conn: &mut Connection, sql: &str| -> Result<String, String> {
        let mut st = conn.prepare(sql).map_err(|e| format!("{e:?}"))?;
        let n = st.column_count();
        let rows = st.query(()).map_err(|e| format!("{e:?}"))?;
        let mut out = vec![];
        for row in rows {
            for i in 0..n {
                let v = row
                    .get::<Option<String>>(i)
                    .map(|v| format!("{v:?}"))
                    .or_else(|_| {
                        row.get::<Option<rust_decimal::Decimal>>(i)
                            .map(|v| format!("{v:?}"))
                    })
                    .or_else(|_| row.get::<Option<i64>>(i).map(|v| format!("{v:?}")))
                    .or_else(|_| row.get::<Option<f64>>(i).map(|v| format!("{v:?}")))
                    .or_else(|_| row.get::<Option<bool>>(i).map(|v| format!("{v:?}")))
                    .or_else(|_| {
                        row.get::<Option<chrono::NaiveDateTime>>(i)
                            .map(|v| format!("{v:?}"))
                    })
                    .or_else(|_| {
                        row.get::<Option<chrono::NaiveDate>>(i)
                            .map(|v| format!("{v:?}"))
                    })
                    .or_else(|_| {
                        row.get::<Option<chrono::NaiveTime>>(i)
                            .map(|v| format!("{v:?}"))
                    })
                    .or_else(|_| {
                        row.get::<Option<chrono::DateTime<chrono_tz::Tz>>>(i)
                            .map(|v| format!("{v:?}"))
                    })
                    .or_else(|_| {
                        row.get::<Option<(chrono::NaiveTime, chrono_tz::Tz)>>(i)
                            .map(|v| format!("{v:?}"))
                    })
                    .unwrap_or_else(|e| format!("<sin getter: {e:?}>"));
                out.push(v);
            }
        }
        Ok(out.join(", "))
    };

    match probe(
        &mut conn,
        "SELECT a.MON$AUTH_METHOD, a.MON$WIRE_ENCRYPTED, a.MON$WIRE_CRYPT_PLUGIN FROM MON$ATTACHMENTS a \
         WHERE a.MON$ATTACHMENT_ID = CURRENT_CONNECTION",
    ) {
        Ok(s) => println!("  OK    auth y WireCrypt: {s}"),
        Err(e) => println!("  FALLA auth y WireCrypt: {e}"),
    }
    match probe(
        &mut conn,
        "SELECT SI, BI, I128, N18, N38, DF16, DF34, TMZ, TSZ, VC, OCT, B FROM T_TIPOS",
    ) {
        Ok(s) => println!("  OK?   tipos: {s}"),
        Err(e) => println!("  FALLA tipos: {e}"),
    }
    match conn.execute("SELEC 1", ()) {
        Err(e) => println!("  OK    error: {e:?}"),
        Ok(_) => println!("  FALLA error: no falló"),
    }
    let t = Instant::now();
    match conn.prepare("SELECT ID, TXT FROM T_BIG").and_then(|mut s| s.query(()).map(|r| r.count())) {
        Ok(n) => println!(
            "  NOTA  {n} filas en {:?}: QueryResult trae TODO a memoria antes de la primera fila (sin streaming)",
            t.elapsed()
        ),
        Err(e) => println!("  FALLA 200 000 filas: {e:?}"),
    }
}

async fn sqlx_suite(c: &Cfg) {
    use sqlx_core::connection::{ConnectOptions, Connection as _};
    use sqlx_firebirdsql::{
        FirebirdConnectOptions as FbConnectOptions, FirebirdConnection as FbConnection,
    };
    println!("\n== sqlx-firebirdsql 0.1.0 (sqlx-core 0.9; PyroStudio usa sqlx 0.8)");
    let url = format!(
        "firebird://{}:{}@{}:{}{}",
        c.user, c.pass, c.host, c.port, c.db
    );
    let opts: Result<FbConnectOptions, _> = url.parse();
    match opts {
        Ok(o) => match o.connect().await {
            Ok(conn) => {
                println!("  OK    conexión (async)");
                let _ = FbConnection::close(conn).await;
            }
            Err(e) => println!("  FALLA conexión: {e}"),
        },
        Err(e) => println!("  FALLA url: {e}"),
    }
}

#[tokio::main]
async fn main() {
    let c = cfg();
    let mut rep = Report { fails: vec![] };
    rsfbclient_suite(&c, &mut rep);
    firebirust_suite(&c);
    sqlx_suite(&c).await;
    let _ = Charset::clone(&rsfbclient::charset::UTF_8);
    if rep.fails.is_empty() {
        println!("\nrsfbclient: todo OK");
    } else {
        println!("\nrsfbclient: fallaron {:?}", rep.fails);
        std::process::exit(1);
    }
}
