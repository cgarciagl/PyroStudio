//! Throwaway probe (never merge): is DuckDB workable inside PyroStudio?
use duckdb::Connection;
use std::time::Instant;

pub fn smoke() -> Result<String, Box<dyn std::error::Error>> {
    let dir = std::env::temp_dir().join(format!("pyro-duck-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let p = |n: &str| dir.join(n).to_string_lossy().replace('\\', "/").replace('\'', "''");
    let (csv, pq) = (p("ventas ñ.csv"), p("ventas ñ.parquet"));
    let c = Connection::open_in_memory()?;
    let mut out = String::new();
    let v: String = c.query_row("SELECT version()", [], |r| r.get(0))?;
    out += &format!("version {v}\n");
    let mut step = |name: &str, sql: &str| -> duckdb::Result<()> {
        let t = Instant::now();
        let n: String = if sql.starts_with("COPY") {
            c.execute(sql, [])?.to_string()
        } else {
            c.query_row(sql, [], |r| r.get::<_, String>(0))?
        };
        out += &format!("{name}: {n} in {:?}\n", t.elapsed());
        Ok(())
    };
    step("write csv 5M", &format!("COPY (SELECT i AS id, i % 1000 AS cliente_id, (i % 9973)/100.0::DECIMAL(12,2) AS total, DATE '2020-01-01' + (i % 2000)::INT AS fecha FROM range(5000000) t(i)) TO '{csv}' (HEADER)"))?;
    step("csv->parquet", &format!("COPY (SELECT * FROM '{csv}') TO '{pq}' (FORMAT parquet)"))?;
    step("types csv", &format!("SELECT string_agg(column_name||' '||column_type, ', ') FROM (DESCRIBE SELECT * FROM '{csv}')"))?;
    step("sum csv", &format!("SELECT (sum(total))::VARCHAR FROM '{csv}'"))?;
    step("sum parquet", &format!("SELECT (sum(total))::VARCHAR FROM '{pq}'"))?;
    drop(step);
    for f in [&csv, &pq] {
        out += &format!("size {}\n", std::fs::metadata(f)?.len());
    }
    // Cancel from another thread, as PyroStudio's stop button would.
    let h = c.interrupt_handle();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(300));
        h.interrupt();
    });
    let t = Instant::now();
    let r = c.query_row("SELECT count(*) FROM range(10000000) a(i), range(1000000) b(j) WHERE (i*j)%7=3", [], |r| r.get::<_, i64>(0));
    out += &format!("cancel after {:?}: {}\n", t.elapsed(), r.is_err());
    let r = c.query_row("SELECT nope FROM range(3)", [], |r| r.get::<_, i64>(0));
    out += &format!("error text: {}\n", r.unwrap_err());
    // Files allowed one by one, everything else locked.
    c.execute_batch(&format!("SET allowed_paths=['{csv}']; SET enable_external_access=false; SET lock_configuration=true;"))?;
    let ok = c.query_row(&format!("SELECT count(*) FROM '{csv}'"), [], |r| r.get::<_, i64>(0));
    let denied = c.query_row(&format!("SELECT count(*) FROM '{pq}'"), [], |r| r.get::<_, i64>(0));
    out += &format!("allowed file {:?}, other file denied {}\n", ok.ok(), denied.is_err());
    std::fs::remove_dir_all(&dir)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use crate::db::backend::{DatabaseBackend, ExportCell, RowStreamItem};
    use duckdb::types::Value;
    use futures_util::StreamExt;

    #[test]
    fn duck_smoke() {
        println!("{}", super::smoke().unwrap());
    }

    /// CSV joined with a live MariaDB table, through PyroStudio's own row stream.
    #[tokio::test]
    async fn duck_joins_mariadb() {
        let url = std::env::var("PYRO_TEST_MYSQL_URL").unwrap();
        let pool = sqlx::mysql::MySqlPoolOptions::new().connect(&url).await.unwrap();
        let b = crate::db::mysql::DirectBackend::new(pool);
        for sql in ["CREATE DATABASE IF NOT EXISTS duckprobe",
            "CREATE OR REPLACE TABLE duckprobe.pedidos (id BIGINT PRIMARY KEY, cliente VARCHAR(50), total DECIMAL(20,4), creado DATETIME)",
            "INSERT INTO duckprobe.pedidos SELECT seq, CONCAT('Cliente ñ ', seq % 1000), 12345678901234.5678, NOW() FROM duckprobe_seq"]
        {
            let sql = sql.replace("duckprobe_seq", "seq_1_to_1000000");
            b.execute_query(&sql, Some(if sql.contains("DATABASE") { "mysql" } else { "duckprobe" })).await.unwrap();
        }
        let c = duckdb::Connection::open_in_memory().unwrap();
        c.execute_batch("CREATE TABLE pedidos (id BIGINT, cliente VARCHAR, total DECIMAL(20,4), creado TIMESTAMP)").unwrap();
        let t = std::time::Instant::now();
        let mut rows = b.stream_rows("SELECT * FROM pedidos", Some("duckprobe")).await.unwrap();
        {
            let mut app = c.appender("pedidos").unwrap();
            let mut first = true;
            while let Some(item) = rows.next().await {
                if let RowStreamItem::Row(cells) = item.unwrap() {
                    if first { println!("cells {cells:?}"); first = false; }
                    let v: Vec<Value> = cells.into_iter().map(|c| match c {
                        ExportCell::Blank => Value::Null,
                        ExportCell::Bool(b) => Value::Boolean(b),
                        ExportCell::Number(n) => Value::Double(n),
                        ExportCell::Text { value, .. } => Value::Text(value),
                    }).collect();
                    app.append_row(duckdb::appender_params_from_iter(v)).unwrap();
                }
            }
        }
        println!("copied 1M rows from MariaDB in {:?}", t.elapsed());
        let csv = std::env::temp_dir().join("duck-join.csv");
        c.execute_batch(&format!("COPY (SELECT 'Cliente ñ '||i AS cliente, 'Zona '||(i%5) AS zona FROM range(1000) t(i)) TO '{}' (HEADER)", csv.display())).unwrap();
        let t = std::time::Instant::now();
        let mut s = c.prepare(&format!("SELECT zona, count(*)::VARCHAR, max(total)::VARCHAR FROM pedidos JOIN '{}' USING (cliente) GROUP BY 1 ORDER BY 1", csv.display())).unwrap();
        let r: Vec<(String, String, String)> = s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().map(|x| x.unwrap()).collect();
        println!("join in {:?}: {r:?}", t.elapsed());
        assert_eq!(r.len(), 5);
    }
}
