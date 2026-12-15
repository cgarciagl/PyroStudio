//! Pruebas con mssql-tds 0.5 (driver oficial de Microsoft en Rust).

use std::time::{Duration, Instant};

use chrono::{Duration as CDuration, NaiveDate};
use mssql_tds::connection::client_context::{ClientContext, TdsAuthenticationMethod};
use mssql_tds::connection::tds_client::{ExecuteOptions, ResultSet, StatementResult, TdsClient};
use mssql_tds::connection_provider::tds_connection_provider::TdsConnectionProvider;
use mssql_tds::core::{CancelHandle, EncryptionSetting};
use mssql_tds::datatypes::column_values::{ColumnValues, SqlTime};
use mssql_tds::error::Error;

use crate::{hex, report, short, Cfg, TYPES_2025_SQL, TYPES_SQL};

type R<T> = Result<T, Error>;

/// `PYRO_TEST_MSSQL_SERVER` cambia el destino: `localhost` (memoria compartida
/// en Windows), `np:\\.\pipe\sql\query`, `localhost\SQLEXPRESS` (SQL Browser),
/// `(localdb)\MSSQLLocalDB`. `PYRO_TEST_MSSQL_AUTH=integrated` usa la cuenta
/// de Windows (SSPI) o el ticket de Kerberos (GSSAPI).
fn datasource(c: &Cfg) -> String {
    std::env::var("PYRO_TEST_MSSQL_SERVER").unwrap_or_else(|_| format!("tcp:{},{}", c.host, c.port))
}

async fn connect_with(c: &Cfg, mode: EncryptionSetting) -> R<TdsClient> {
    let mut ctx = ClientContext::default();
    if std::env::var("PYRO_TEST_MSSQL_AUTH").as_deref() == Ok("integrated") {
        ctx.tds_authentication_method = TdsAuthenticationMethod::SSPI;
    } else {
        ctx.user_name = c.user.clone();
        ctx.password = c.pass.clone();
    }
    ctx.database = c.db.clone();
    ctx.application_name = "PyroStudio spike".into();
    ctx.encryption_options.mode = mode;
    ctx.encryption_options.trust_server_certificate = true;
    TdsConnectionProvider {}.create_client(ctx, &datasource(c), None).await
}

/// Solo conectar y decir cómo: para autenticación de Windows, LocalDB,
/// instancias con nombre y canalizaciones.
pub async fn connect_only(c: &Cfg) {
    let t = Instant::now();
    let name = format!("conectar a {:?}", datasource(c));
    let r = async {
        let mut cl = connect(c).await?;
        let ms = t.elapsed().as_millis();
        let r = first_row(&mut cl, "SELECT CONCAT(@@SERVERNAME, ' ', CAST(SERVERPROPERTY('ProductVersion') AS nvarchar(30)), ' usuario=', SUSER_SNAME(), ' transporte=', CAST(CONNECTIONPROPERTY('net_transport') AS nvarchar(40)), ' auth=', CAST(CONNECTIONPROPERTY('auth_scheme') AS nvarchar(40)), ' base=', DB_NAME())").await?;
        Ok::<_, Error>(format!("{} en {ms} ms", cell_text(&r[0])))
    }
    .await;
    report(&name, r);
}

async fn connect(c: &Cfg) -> R<TdsClient> {
    connect_with(c, EncryptionSetting::Required).await
}

/// `time_nanoseconds` viene en unidades de 10^-scale segundos (pese al nombre).
fn nanos(t: &SqlTime) -> u64 {
    t.time_nanoseconds * 10u64.pow(9 - t.scale.min(9) as u32)
}

fn time_text(t: &SqlTime) -> String {
    let ns = nanos(t);
    let secs = ns / 1_000_000_000;
    let frac = ns % 1_000_000_000;
    let mut s = format!("{:02}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60);
    if t.scale > 0 {
        let f = format!("{frac:09}");
        s.push('.');
        s.push_str(&f[..t.scale as usize]);
    }
    s
}

fn day0001(days: u32) -> String {
    (NaiveDate::from_ymd_opt(1, 1, 1).unwrap() + CDuration::days(days as i64)).to_string()
}

/// Lo que haría la rejilla: cualquier valor como texto.
pub fn cell_text(v: &ColumnValues) -> String {
    match v {
        ColumnValues::Null => "NULL".into(),
        ColumnValues::TinyInt(x) => x.to_string(),
        ColumnValues::SmallInt(x) => x.to_string(),
        ColumnValues::Int(x) => x.to_string(),
        ColumnValues::BigInt(x) => x.to_string(),
        ColumnValues::Real(x) => x.to_string(),
        ColumnValues::Float(x) => x.to_string(),
        ColumnValues::Decimal(d) | ColumnValues::Numeric(d) => d.to_string(),
        ColumnValues::Bit(b) => b.to_string(),
        ColumnValues::String(s) => s.to_utf8_string(),
        ColumnValues::DateTime(d) => {
            // días desde 1900-01-01 y tics de 1/300 s
            let date = NaiveDate::from_ymd_opt(1900, 1, 1).unwrap() + CDuration::days(d.days as i64);
            let ms = (d.time as u64 * 10 + 1) / 3;
            format!("{date} {:02}:{:02}:{:02}.{:03}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000)
        }
        ColumnValues::SmallDateTime(d) => {
            let date = NaiveDate::from_ymd_opt(1900, 1, 1).unwrap() + CDuration::days(d.days as i64);
            format!("{date} {:02}:{:02}:00", d.time / 60, d.time % 60)
        }
        ColumnValues::Date(d) => day0001(d.get_days()),
        ColumnValues::Time(t) => time_text(t),
        ColumnValues::DateTime2(d) => format!("{} {}", day0001(d.days), time_text(&d.time)),
        ColumnValues::DateTimeOffset(d) => {
            // el valor viene en UTC; se muestra en la hora local del offset
            let (dd, tt) = (d.datetime2.days, nanos(&d.datetime2.time) as i64);
            let utc = NaiveDate::from_ymd_opt(1, 1, 1).unwrap().and_hms_opt(0, 0, 0).unwrap()
                + CDuration::days(dd as i64)
                + CDuration::nanoseconds(tt);
            let local = utc + CDuration::minutes(d.offset as i64);
            let scale = d.datetime2.time.scale;
            let day_ns = (local - local.date().and_hms_opt(0, 0, 0).unwrap()).num_nanoseconds().unwrap_or(0) as u64;
            let t = SqlTime { time_nanoseconds: day_ns / 10u64.pow(9 - scale.min(9) as u32), scale };
            format!(
                "{} {} {}{:02}:{:02}",
                local.date(),
                time_text(&t),
                if d.offset < 0 { '-' } else { '+' },
                d.offset.abs() / 60,
                d.offset.abs() % 60
            )
        }
        ColumnValues::SmallMoney(m) => {
            let v = m.int_val as i64;
            format!("{}{}.{:04}", if v < 0 { "-" } else { "" }, v.abs() / 10_000, v.abs() % 10_000)
        }
        ColumnValues::Money(m) => {
            let v = ((m.msb_part as i64) << 32) | (m.lsb_part as u32 as i64);
            format!("{}{}.{:04}", if v < 0 { "-" } else { "" }, v.unsigned_abs() / 10_000, v.unsigned_abs() % 10_000)
        }
        ColumnValues::Bytes(b) => hex(b),
        ColumnValues::Xml(x) => x.as_string(),
        ColumnValues::Uuid(u) => u.to_string(),
        ColumnValues::Json(j) => j.as_string(),
        ColumnValues::Vector(v) => format!("{:?}", v.as_f32().unwrap_or(&[])),
    }
}

/// Ejecuta un lote y devuelve todos los resultados: filas como texto o conteos.
async fn run_batch(cl: &mut TdsClient, sql: &str) -> R<Vec<String>> {
    let mut out = vec![];
    let mut st = cl.execute(sql.to_string(), ()).await?;
    loop {
        match st {
            StatementResult::Rows => {
                let names: Vec<String> = cl
                    .get_metadata()
                    .iter()
                    .map(|m| format!("{}[{:?}]", m.column_name, m.data_type))
                    .collect();
                let mut rows = vec![];
                while let Some(r) = cl.next_row().await? {
                    rows.push(
                        r.iter()
                            .zip(&names)
                            .map(|(v, n)| format!("{n}={}", short(&cell_text(v))))
                            .collect::<Vec<_>>()
                            .join(", "),
                    );
                }
                out.push(format!("filas: {}", rows.join(" ; ")));
            }
            StatementResult::NoRows { rows_affected } => out.push(format!("conteo: {rows_affected:?}")),
            StatementResult::End => break,
        }
        st = cl.advance().await?;
    }
    for m in cl.take_info_messages() {
        out.push(format!("mensaje {}: {}", m.number, m.message));
    }
    Ok(out)
}

async fn first_row(cl: &mut TdsClient, sql: &str) -> R<Vec<ColumnValues>> {
    cl.execute(sql.to_string(), ()).await?;
    let r = if cl.on_rows() { cl.next_row().await? } else { None };
    cl.close_query().await?;
    r.ok_or_else(|| Error::UsageError("sin filas".into()))
}

async fn alive(cl: &mut TdsClient) -> bool {
    first_row(cl, "SELECT 1").await.is_ok()
}

fn sql_error(e: &Error) -> Option<String> {
    if let Error::SqlServerError { diagnostics } = e {
        let x = diagnostics.errors.first()?;
        Some(format!(
            "número {} estado {} clase {} línea {:?} proc {:?}: {}",
            x.number, x.state, x.class, x.line_number, x.proc_name, x.message
        ))
    } else {
        None
    }
}

pub async fn run(c: &Cfg) {
    // 1. Conexión cifrada (TDS 7.4 con TLS) y TDS 8 estricto
    let t = Instant::now();
    let mut cl = match connect(c).await {
        Ok(x) => x,
        Err(e) => return report::<String, _>("conectar", Err(e)),
    };
    let ms = t.elapsed().as_millis();
    report(
        "conectar con TLS (Required) y usuario SQL",
        first_row(&mut cl, "SELECT CONCAT(CAST(SERVERPROPERTY('ProductVersion') AS nvarchar(30)), ' encrypt=', encrypt_option, ' auth=', auth_scheme, ' tds=0x', CONVERT(varchar(10), CAST(protocol_version AS varbinary(4)), 2)) FROM sys.dm_exec_connections WHERE session_id = @@SPID")
            .await
            .map(|r| format!("{} en {ms} ms", cell_text(&r[0]))),
    );
    let major: i32 = match first_row(&mut cl, "SELECT CAST(SERVERPROPERTY('ProductMajorVersion') AS int)").await {
        Ok(r) => cell_text(&r[0]).parse().unwrap_or(0),
        Err(_) => 0,
    };
    if major >= 16 {
        // Informativo: TDS 8 estricto exige que el servidor tenga un certificado
        // configurado; el autogenerado del contenedor no sirve.
        match connect_with(c, EncryptionSetting::Strict).await {
            Ok(mut k) => println!("  INFO  TDS 8 estricto: {:?}", first_row(&mut k, "SELECT CONCAT('tds=0x', CONVERT(varchar(10), CAST(protocol_version AS varbinary(4)), 2)) FROM sys.dm_exec_connections WHERE session_id = @@SPID").await.map(|r| cell_text(&r[0]))),
            Err(e) => println!("  INFO  TDS 8 estricto no probado: {e} (el servidor necesita un certificado configurado)"),
        }
    }

    // 2. Tipos como texto
    match run_batch(&mut cl, TYPES_SQL).await {
        Ok(v) => {
            println!("  OK    tipos como texto:");
            for s in v[0].trim_start_matches("filas: ").split(", ") {
                println!("          {s}");
            }
        }
        Err(e) => report::<String, _>("tipos como texto", Err(e)),
    }
    if major >= 17 {
        report("tipos de SQL Server 2025 (json, vector)", run_batch(&mut cl, TYPES_2025_SQL).await.map(|v| v.join(" | ")));
    }
    report("sql_variant de fecha", run_batch(&mut cl, "SELECT CAST(SYSDATETIME() AS sql_variant) AS v").await.map(|v| v.join(" | ")));
    report("conexión viva tras los tipos", Ok::<_, String>(alive(&mut cl).await));

    // 3. Collations heredadas
    report(
        "varchar con collations de otras páginas de código",
        run_batch(&mut cl, "SELECT latin, cirilico, chino, japones, griego, texto_viejo, ntexto_viejo, imagen FROM dbo.legado").await.map(|v| v.join(" | ")),
    );

    // 4. Streaming
    let t = Instant::now();
    let r: R<String> = async {
        cl.execute("SELECT id, nombre, valor FROM dbo.grande ORDER BY id".into(), ()).await?;
        let mut n = 0u64;
        let mut first = None;
        while let Some(_r) = cl.next_row().await? {
            n += 1;
            if first.is_none() {
                first = Some(t.elapsed());
            }
        }
        cl.close_query().await?;
        Ok(format!("{n} filas en {:?}, primera a los {:?}", t.elapsed(), first.unwrap_or_default()))
    }
    .await;
    report("streaming de 200 000 filas", r);

    // 5. Paginación
    report(
        "OFFSET … FETCH",
        run_batch(&mut cl, "SELECT MIN(id), MAX(id), COUNT(*) FROM (SELECT id FROM dbo.grande ORDER BY id OFFSET 1000 ROWS FETCH NEXT 50 ROWS ONLY) x").await.map(|v| v.join(" ")),
    );

    // 6. Errores
    for sql in [
        "SELECT 1/0",
        "SELECT *\nFROM no_existe",
        "SELEC 1",
        "EXEC dbo.suma 1",
        "RAISERROR('falla propia %d', 16, 3, 42)",
        "THROW 50001, N'excepción con ñ', 1",
    ] {
        let name = format!("error en {:?}", sql.replace('\n', " "));
        match run_batch(&mut cl, sql).await {
            Err(e) => match sql_error(&e) {
                Some(s) => report(&name, Ok::<_, String>(s)),
                None => report::<String, _>(&name, Err(format!("error que no es del servidor: {e}"))),
            },
            Ok(v) => report::<String, _>(&name, Err(format!("se esperaba error: {v:?}"))),
        }
    }
    report("conexión viva tras los errores", if alive(&mut cl).await { Ok("sí") } else { Err("no") });
    report(
        "error a mitad de un lote: lo previo se aplica",
        async {
            let _ = run_batch(&mut cl, "CREATE TABLE #t (x int); INSERT #t VALUES (1); SELECT 1/0; INSERT #t VALUES (2)").await;
            run_batch(&mut cl, "SELECT COUNT(*) FROM #t").await
        }
        .await
        .map(|v| v.join(" ")),
    );

    // 7. Lotes con varios resultados, conteos y PRINT
    report(
        "lote con varios resultados, conteos y PRINT",
        run_batch(&mut cl, "SET NOCOUNT OFF; SELECT 1 AS a; UPDATE dbo.grande SET valor = valor WHERE id <= 3; PRINT 'hola'; RAISERROR('aviso', 10, 1); SELECT 2 AS b, 3 AS c")
            .await
            .map(|v| v.join(" | ")),
    );
    report(
        "procedimiento: RETURN, OUTPUT y PRINT",
        run_batch(&mut cl, "DECLARE @r int, @rc int; EXEC @rc = dbo.suma 2, 3, @r OUTPUT; SELECT @r AS r, @rc AS rc").await.map(|v| v.join(" | ")),
    );
    report(
        "GO lo separa el cliente (el servidor lo rechaza)",
        match run_batch(&mut cl, "SELECT 1;\nGO\nSELECT 2").await {
            Err(e) => Ok(format!("rechazado: {}", sql_error(&e).unwrap_or(e.to_string()))),
            Ok(v) => Err(format!("el servidor aceptó GO: {v:?}")),
        },
    );

    // 8. Transacciones y DDL
    report(
        "rollback de DDL y datos",
        async {
            run_batch(&mut cl, "BEGIN TRAN; CREATE TABLE dbo.tmp_tx (x int); INSERT dbo.tmp_tx VALUES (1); ROLLBACK").await?;
            run_batch(&mut cl, "SELECT OBJECT_ID('dbo.tmp_tx') AS id, @@TRANCOUNT AS tc").await
        }
        .await
        .map(|v| v.join(" ")),
    );

    // 9. Catálogo
    let t = Instant::now();
    report(
        "catálogo sys.columns",
        async {
            cl.execute("SELECT s.name, o.name, c.name, t.name, c.max_length, c.precision, c.scale, c.is_nullable, c.is_identity FROM sys.columns c JOIN sys.all_objects o ON o.object_id = c.object_id JOIN sys.schemas s ON s.schema_id = o.schema_id JOIN sys.types t ON t.user_type_id = c.user_type_id".into(), ()).await?;
            let mut n = 0;
            while cl.next_row().await?.is_some() {
                n += 1;
            }
            cl.close_query().await?;
            Ok::<_, Error>(format!("{n} columnas en {:?}", t.elapsed()))
        }
        .await,
    );

    // 10. Planes
    report(
        "SET SHOWPLAN_XML (plan estimado)",
        async {
            run_batch(&mut cl, "SET SHOWPLAN_XML ON").await?;
            let r = run_batch(&mut cl, "SELECT * FROM dbo.grande WHERE id = 5").await;
            run_batch(&mut cl, "SET SHOWPLAN_XML OFF").await?;
            r
        }
        .await
        .map(|v| v.join(" ")),
    );
    report(
        "SET STATISTICS XML (plan real)",
        run_batch(&mut cl, "SET STATISTICS XML ON; SELECT COUNT(*) FROM dbo.grande WHERE valor > 10; SET STATISTICS XML OFF").await.map(|v| v.join(" | ")),
    );

    // 11. Cancelar con CancelHandle (ATTENTION) desde otra tarea
    let t = Instant::now();
    let handle = CancelHandle::new();
    let r = {
        let opts = ExecuteOptions { cancel: Some(&handle), ..Default::default() };
        let canceller = async {
            tokio::time::sleep(Duration::from_millis(1500)).await;
            handle.cancel();
            std::future::pending::<()>().await
        };
        tokio::select! {
            r = cl.execute("WAITFOR DELAY '00:00:30'; SELECT 1".into(), opts) => r,
            _ = canceller => unreachable!(),
        }
    };
    let _ = cl.close_query().await;
    let ok = alive(&mut cl).await;
    report(
        "cancelar una consulta larga",
        match r {
            Err(e) if ok => Ok(format!("cancelada en {:?} ({e}), conexión viva", t.elapsed())),
            Err(e) => Err(format!("cancelada ({e}) pero la conexión quedó inservible")),
            Ok(_) => Err("terminó sin cancelarse".into()),
        },
    );
    // y con tiempo límite por consulta
    let t = Instant::now();
    let r = cl.execute("WAITFOR DELAY '00:00:30'".into(), ExecuteOptions { timeout: Some(2), ..Default::default() }).await;
    let _ = cl.close_query().await;
    let ok = alive(&mut cl).await;
    report(
        "tiempo límite por consulta (2 s)",
        match r {
            Err(e) => Ok(format!("cortada en {:?} ({e}); conexión viva = {ok}", t.elapsed())),
            Ok(_) => Err("no se cortó".to_string()),
        },
    );

    // 12. Varias conexiones a la vez
    let t = Instant::now();
    let mut handles = vec![];
    for i in 0..8 {
        let c2 = crate::Cfg { host: c.host.clone(), port: c.port, user: c.user.clone(), pass: c.pass.clone(), db: c.db.clone() };
        handles.push(tokio::spawn(async move {
            let mut k = connect(&c2).await?;
            let r = first_row(&mut k, &format!("WAITFOR DELAY '00:00:01'; SELECT {i}")).await?;
            Ok::<_, Error>(cell_text(&r[0]))
        }));
    }
    let mut got = vec![];
    for h in handles {
        got.push(h.await.map_err(|e| e.to_string()).and_then(|r| r.map_err(|e| e.to_string())));
    }
    report(
        "8 conexiones en paralelo (WAITFOR 1 s cada una)",
        if got.iter().all(|x| x.is_ok()) { Ok(format!("{:?} en {:?}", got.iter().map(|x| x.clone().unwrap()).collect::<Vec<_>>(), t.elapsed())) } else { Err(format!("{got:?}")) },
    );
}
