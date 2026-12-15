//! Pruebas con tiberius 0.13.

use std::time::{Duration, Instant};

use futures_util::TryStreamExt;
use tiberius::{AuthMethod, Client, ColumnData, Config, EncryptionLevel, FromSql, QueryItem, Row};
use tokio::net::TcpStream;
use tokio_util::compat::{Compat, TokioAsyncWriteCompatExt};

use crate::{hex, report, short, Cfg, TYPES_2025_SQL, TYPES_SQL};

type Conn = Client<Compat<TcpStream>>;

async fn connect(c: &Cfg) -> tiberius::Result<Conn> {
    let mut cfg = Config::new();
    cfg.host(&c.host);
    cfg.port(c.port);
    cfg.database(&c.db);
    cfg.authentication(AuthMethod::sql_server(&c.user, &c.pass));
    cfg.encryption(EncryptionLevel::Required);
    cfg.trust_cert();
    cfg.application_name("PyroStudio spike");
    let tcp = TcpStream::connect(cfg.get_addr()).await?;
    tcp.set_nodelay(true)?;
    Client::connect(cfg, tcp.compat_write()).await
}

/// Lo que haría la rejilla: cualquier valor como texto.
pub fn cell_text(v: &ColumnData<'static>) -> String {
    use chrono::{DateTime, FixedOffset, NaiveDate, NaiveDateTime, NaiveTime};
    let r: tiberius::Result<String> = (|| {
        Ok(match v {
            ColumnData::U8(x) => x.map(|x| x.to_string()),
            ColumnData::I16(x) => x.map(|x| x.to_string()),
            ColumnData::I32(x) => x.map(|x| x.to_string()),
            ColumnData::I64(x) => x.map(|x| x.to_string()),
            ColumnData::F32(x) => x.map(|x| x.to_string()),
            ColumnData::F64(x) => x.map(|x| x.to_string()),
            ColumnData::Bit(x) => x.map(|x| x.to_string()),
            ColumnData::String(x) => x.as_ref().map(|s| s.to_string()),
            ColumnData::Guid(x) => x.map(|x| x.to_string()),
            ColumnData::Binary(x) => x.as_ref().map(|b| hex(b)),
            ColumnData::Numeric(x) => x.map(|n| n.to_string()),
            ColumnData::Xml(x) => x.as_ref().map(|x| x.to_string()),
            ColumnData::DateTime(_) | ColumnData::SmallDateTime(_) | ColumnData::DateTime2(_) => {
                NaiveDateTime::from_sql(v)?.map(|d| d.format("%Y-%m-%d %H:%M:%S%.f").to_string())
            }
            ColumnData::Date(_) => NaiveDate::from_sql(v)?.map(|d| d.to_string()),
            ColumnData::Time(_) => NaiveTime::from_sql(v)?.map(|d| d.format("%H:%M:%S%.f").to_string()),
            ColumnData::DateTimeOffset(_) => {
                DateTime::<FixedOffset>::from_sql(v)?.map(|d| d.format("%Y-%m-%d %H:%M:%S%.f %:z").to_string())
            }
        }
        .unwrap_or_else(|| "NULL".into()))
    })();
    r.unwrap_or_else(|e| format!("<error {e}>"))
}

fn row_text(r: &Row) -> Vec<String> {
    r.cells()
        .map(|(c, v)| format!("{}[{:?}]={}", c.name(), c.column_type(), short(&cell_text(v))))
        .collect()
}

async fn one_row(conn: &mut Conn, sql: &str) -> tiberius::Result<Row> {
    conn.simple_query(sql)
        .await?
        .into_row()
        .await?
        .ok_or_else(|| tiberius::error::Error::Protocol("sin filas".into()))
}

async fn alive(conn: &mut Conn) -> bool {
    one_row(conn, "SELECT 1").await.is_ok()
}

pub async fn run(c: &Cfg) {
    // 1. Conexión cifrada
    let t = Instant::now();
    let mut conn = match connect(c).await {
        Ok(x) => x,
        Err(e) => return report::<String, _>("conectar", Err(e)),
    };
    let ms = t.elapsed().as_millis();
    report(
        "conectar con TLS (Required) y usuario SQL",
        one_row(&mut conn, "SELECT CONCAT(CAST(SERVERPROPERTY('ProductVersion') AS nvarchar(30)), ' ', CAST(SERVERPROPERTY('Edition') AS nvarchar(60)), ' encrypt=', encrypt_option, ' auth=', auth_scheme, ' proto=', protocol_type, ' tds=0x', CONVERT(varchar(10), CAST(protocol_version AS varbinary(4)), 2)) FROM sys.dm_exec_connections WHERE session_id = @@SPID")
            .await
            .map(|r| format!("{} en {ms} ms", r.get::<&str, _>(0).unwrap_or(""))),
    );

    // 2. Tipos como texto
    match one_row(&mut conn, TYPES_SQL).await {
        Ok(r) => {
            println!("  OK    tipos como texto:");
            for s in row_text(&r) {
                println!("          {s}");
            }
        }
        Err(e) => report::<String, _>("tipos como texto", Err(e)),
    }
    let major: i32 = one_row(&mut conn, "SELECT CAST(SERVERPROPERTY('ProductMajorVersion') AS int)")
        .await
        .ok()
        .and_then(|r| r.get::<i32, _>(0))
        .unwrap_or(0);
    if major >= 17 {
        report("tipos de SQL Server 2025 (json, vector)", one_row(&mut conn, TYPES_2025_SQL).await.map(|r| row_text(&r).join(" | ")));
    }
    for (name, sql) in [
        ("sql_variant de fecha", "SELECT CAST(SYSDATETIME() AS sql_variant) AS v"),
        ("CLR como texto (ToString)", "SELECT geography::Point(19.43,-99.13,4326).ToString() AS g, hierarchyid::Parse('/1/2/').ToString() AS h"),
    ] {
        report(name, one_row(&mut conn, sql).await.map(|r| row_text(&r).join(" | ")));
    }
    report("conexión viva tras los tipos", Ok::<_, String>(alive(&mut conn).await));

    // 3. Collations heredadas
    report(
        "varchar con collations de otras páginas de código",
        one_row(&mut conn, "SELECT latin, cirilico, chino, japones, griego, texto_viejo, ntexto_viejo, imagen FROM dbo.legado")
            .await
            .map(|r| row_text(&r).join(" | ")),
    );

    // 4. Streaming
    let t = Instant::now();
    let r: tiberius::Result<String> = async {
        let mut s = conn.simple_query("SELECT id, nombre, valor FROM dbo.grande ORDER BY id").await?;
        let mut first = None;
        let mut n = 0u64;
        while let Some(item) = s.try_next().await? {
            if let QueryItem::Row(_) = item {
                n += 1;
                if first.is_none() {
                    first = Some(t.elapsed());
                }
            }
        }
        Ok(format!("{n} filas en {:?}, primera a los {:?}", t.elapsed(), first.unwrap_or_default()))
    }
    .await;
    report("streaming de 200 000 filas", r);

    // 5. Paginación
    report(
        "OFFSET … FETCH",
        one_row(&mut conn, "SELECT MIN(id), MAX(id), COUNT(*) FROM (SELECT id FROM dbo.grande ORDER BY id OFFSET 1000 ROWS FETCH NEXT 50 ROWS ONLY) x")
            .await
            .map(|r| format!("{:?}..{:?} ({:?})", r.get::<i32, _>(0), r.get::<i32, _>(1), r.get::<i32, _>(2))),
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
        let r = conn.simple_query(sql).await;
        let r = match r {
            Ok(s) => s.into_results().await.map(|_| ()),
            Err(e) => Err(e),
        };
        match r {
            Err(tiberius::error::Error::Server(e)) => report(
                &format!("error en {:?}", sql.replace('\n', " ")),
                Ok::<_, String>(format!(
                    "número {} estado {} clase {} línea {} proc {:?}: {}",
                    e.code(),
                    e.state(),
                    e.class(),
                    e.line(),
                    e.procedure(),
                    e.message()
                )),
            ),
            other => report::<String, _>(&format!("error en {sql:?}"), Err(format!("se esperaba error del servidor: {other:?}"))),
        }
    }
    report("conexión viva tras los errores", if alive(&mut conn).await { Ok("sí") } else { Err("no") });
    report(
        "error a mitad de un lote: lo previo se aplica",
        async {
            let _ = conn.simple_query("CREATE TABLE #t (x int); INSERT #t VALUES (1); SELECT 1/0; INSERT #t VALUES (2)").await?.into_results().await;
            Ok::<_, tiberius::error::Error>(format!(
                "filas en #t = {:?}",
                one_row(&mut conn, "SELECT COUNT(*) FROM #t").await?.get::<i32, _>(0)
            ))
        }
        .await,
    );

    // 7. Lotes con varios resultados, filas afectadas y mensajes PRINT
    report(
        "lote con varios resultados y conteos",
        async {
            let s = conn
                .simple_query("SET NOCOUNT OFF; SELECT 1 AS a; UPDATE dbo.grande SET valor = valor WHERE id <= 3; PRINT 'hola'; SELECT 2 AS b, 3 AS c")
                .await?;
            let rs = s.into_results().await?;
            Ok::<_, tiberius::error::Error>(format!("{} resultados con filas (los conteos y PRINT no se exponen en QueryStream)", rs.len()))
        }
        .await,
    );
    report(
        "execute: filas afectadas por sentencia",
        async {
            let r = conn.execute("UPDATE dbo.grande SET valor = valor WHERE id <= 3; DELETE FROM dbo.grande WHERE id < 0", &[]).await?;
            Ok::<_, tiberius::error::Error>(format!("{:?}", r.rows_affected()))
        }
        .await,
    );
    report(
        "procedimiento: RETURN y OUTPUT",
        async {
            let s = conn
                .simple_query("DECLARE @r int, @rc int; EXEC @rc = dbo.suma 2, 3, @r OUTPUT; SELECT @r AS r, @rc AS rc")
                .await?;
            let rs = s.into_results().await?;
            Ok::<_, tiberius::error::Error>(rs.iter().map(|x| x.iter().map(|r| row_text(r).join(",")).collect::<Vec<_>>().join(";")).collect::<Vec<_>>().join(" / "))
        }
        .await,
    );
    report(
        "GO lo separa el cliente (el servidor lo rechaza)",
        match conn.simple_query("SELECT 1;\nGO\nSELECT 2").await {
            Ok(s) => match s.into_results().await {
                Err(e) => Ok(format!("rechazado: {e}")),
                Ok(_) => Err("el servidor aceptó GO".to_string()),
            },
            Err(e) => Ok(format!("rechazado: {e}")),
        },
    );

    // 8. Parámetros
    report(
        "consulta con parámetros @P1",
        async {
            let rows = conn.query("SELECT @P1 + 1 AS n, @P2 AS s", &[&41i32, &"ñ😀"]).await?.into_first_result().await?;
            Ok::<_, tiberius::error::Error>(row_text(&rows[0]).join(", "))
        }
        .await,
    );

    // 9. Transacciones y DDL
    report(
        "rollback de DDL y datos",
        async {
            conn.simple_query("BEGIN TRAN; CREATE TABLE dbo.tmp_tx (x int); INSERT dbo.tmp_tx VALUES (1); ROLLBACK").await?.into_results().await?;
            let r = one_row(&mut conn, "SELECT OBJECT_ID('dbo.tmp_tx')").await?;
            Ok::<_, tiberius::error::Error>(format!("OBJECT_ID tras rollback = {:?}", r.get::<i32, _>(0)))
        }
        .await,
    );
    report(
        "transacción con API (TM_BEGIN_XACT) y rollback",
        async {
            conn.begin_transaction().await?;
            conn.execute("UPDATE dbo.grande SET nombre = N'cambiado' WHERE id = 1", &[]).await?;
            conn.rollback_transaction().await?;
            let r = one_row(&mut conn, "SELECT nombre FROM dbo.grande WHERE id = 1").await?;
            Ok::<_, tiberius::error::Error>(format!("nombre = {:?}, @@TRANCOUNT = {:?}", r.get::<&str, _>(0).map(str::to_string), one_row(&mut conn, "SELECT @@TRANCOUNT").await?.get::<i32, _>(0)))
        }
        .await,
    );

    // 10. Catálogo
    let t = Instant::now();
    report(
        "catálogo sys.columns",
        async {
            let rows = conn
                .simple_query("SELECT s.name, o.name, c.name, t.name, c.max_length, c.precision, c.scale, c.is_nullable, c.is_identity FROM sys.columns c JOIN sys.all_objects o ON o.object_id = c.object_id JOIN sys.schemas s ON s.schema_id = o.schema_id JOIN sys.types t ON t.user_type_id = c.user_type_id")
                .await?
                .into_first_result()
                .await?;
            Ok::<_, tiberius::error::Error>(format!("{} columnas en {:?}", rows.len(), t.elapsed()))
        }
        .await,
    );

    // 11. Plan sin ejecutar y plan real
    report(
        "SET SHOWPLAN_XML (plan estimado)",
        async {
            conn.simple_query("SET SHOWPLAN_XML ON").await?.into_results().await?;
            let r = one_row(&mut conn, "SELECT * FROM dbo.grande WHERE id = 5").await;
            conn.simple_query("SET SHOWPLAN_XML OFF").await?.into_results().await?;
            let r = r?;
            let txt = short(&cell_text(r.cells().next().unwrap().1));
            Ok::<_, tiberius::error::Error>(txt)
        }
        .await,
    );
    report(
        "SET STATISTICS XML (plan real)",
        async {
            let rs = conn.simple_query("SET STATISTICS XML ON; SELECT COUNT(*) FROM dbo.grande WHERE valor > 10; SET STATISTICS XML OFF").await?.into_results().await?;
            Ok::<_, tiberius::error::Error>(format!("{} resultados; el último: {}", rs.len(), rs.last().and_then(|x| x.first()).map(|r| short(&cell_text(r.cells().next().unwrap().1))).unwrap_or_default()))
        }
        .await,
    );

    // 12. Cancelar
    let t = Instant::now();
    let fut = async {
        let s = conn.simple_query("WAITFOR DELAY '00:00:30'; SELECT 1").await?;
        s.into_results().await
    };
    let timed = tokio::time::timeout(Duration::from_millis(1500), fut).await;
    let r: Result<String, String> = match timed {
        Ok(r) => Err(format!("terminó antes de cancelar: {r:?}")),
        Err(_) => match conn.cancel_query().await {
            Ok(()) => {
                let ok = alive(&mut conn).await;
                if ok {
                    Ok(format!("cancelada (attention) en {:?}, conexión viva", t.elapsed()))
                } else {
                    Err("la conexión quedó inservible tras cancelar".into())
                }
            }
            Err(e) => {
                let first = alive(&mut conn).await;
                let second = alive(&mut conn).await;
                Err(format!("cancel_query: {e}; después: conexión viva = {first}, {second}"))
            }
        },
    };
    report("cancelar una consulta larga", r);

    // 13. Varias conexiones a la vez
    let t = Instant::now();
    let mut handles = vec![];
    for i in 0..8 {
        let c2 = crate::Cfg { host: c.host.clone(), port: c.port, user: c.user.clone(), pass: c.pass.clone(), db: c.db.clone() };
        handles.push(tokio::spawn(async move {
            let mut k = connect(&c2).await?;
            let r = one_row(&mut k, &format!("WAITFOR DELAY '00:00:01'; SELECT {i}")).await?;
            Ok::<_, tiberius::error::Error>(r.get::<i32, _>(0).unwrap_or(-1))
        }));
    }
    let mut got = vec![];
    for h in handles {
        got.push(h.await.map_err(|e| e.to_string()).and_then(|r| r.map_err(|e| e.to_string())));
    }
    report(
        "8 conexiones en paralelo (WAITFOR 1 s cada una)",
        if got.iter().all(|x| x.is_ok()) { Ok(format!("{:?} en {:?}", got.iter().map(|x| *x.as_ref().unwrap()).collect::<Vec<_>>(), t.elapsed())) } else { Err(format!("{got:?}")) },
    );
}
