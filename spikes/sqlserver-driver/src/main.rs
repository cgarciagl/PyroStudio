//! Fase 0 de docs/SQLSERVER_PLAN.md: prueba de drivers de SQL Server en Rust
//! puro (sin ODBC, FreeTDS ni bibliotecas de Microsoft instaladas).
//!
//! Candidatos:
//! - `tiberius` 0.13 (Prisma, comunitario, el más usado).
//! - `mssql-tds` 0.5 (Microsoft, oficial; `mssql-rs` es su capa con API tipo tiberius).
//!
//! Variables:
//! - `PYRO_TEST_MSSQL_HOST` (localhost), `PYRO_TEST_MSSQL_PORT` (1433)
//! - `PYRO_TEST_MSSQL_USER` (pyro), `PYRO_TEST_MSSQL_PASS` (PyroPass1!), base `pyro`
//!   creada por `setup.sql`.
//! - `PYRO_TEST_MSSQL_ONLY` = `tiberius` o `mssql-tds` para probar uno solo.
//! - `PYRO_TEST_MSSQL_CONNECT_ONLY=1`: solo conectar con mssql-tds, junto con
//!   `PYRO_TEST_MSSQL_SERVER` y `PYRO_TEST_MSSQL_AUTH=integrated` (ver `ms.rs`).
//!
//! Cada prueba imprime OK / FALLA con el detalle. El proceso termina con error
//! si falla alguna prueba.

mod ms;
mod tib;

use std::sync::atomic::{AtomicUsize, Ordering};

pub struct Cfg {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub pass: String,
    pub db: String,
}

pub fn cfg() -> Cfg {
    let env = |k: &str, d: &str| std::env::var(k).unwrap_or_else(|_| d.to_string());
    Cfg {
        host: env("PYRO_TEST_MSSQL_HOST", "localhost"),
        port: env("PYRO_TEST_MSSQL_PORT", "1433").parse().unwrap(),
        user: env("PYRO_TEST_MSSQL_USER", "pyro"),
        pass: env("PYRO_TEST_MSSQL_PASS", "PyroPass1!"),
        db: env("PYRO_TEST_MSSQL_DB", "pyro"),
    }
}

pub static FAILS: AtomicUsize = AtomicUsize::new(0);

pub fn report<T: std::fmt::Display, E: std::fmt::Display>(name: &str, r: Result<T, E>) {
    match r {
        Ok(v) => println!("  OK    {name}: {v}"),
        Err(e) => {
            FAILS.fetch_add(1, Ordering::SeqCst);
            println!("  FALLA {name}: {e}")
        }
    }
}

/// Consulta con todos los tipos de SQL Server que la rejilla debe poder mostrar
/// como texto. Las columnas de SQL Server 2025 (json, vector) van aparte.
pub const TYPES_SQL: &str = "SELECT
  CAST(1 AS bit) AS t_bit, CAST(255 AS tinyint) AS t_tinyint, CAST(-32768 AS smallint) AS t_smallint,
  CAST(-2147483648 AS int) AS t_int, CAST(-9223372036854775808 AS bigint) AS t_bigint,
  CAST('12345678901234567890123456.123456789012' AS decimal(38,12)) AS t_dec38,
  CAST('-99999999999999.9999' AS numeric(18,4)) AS t_num18,
  CAST(922337203685477.5807 AS money) AS t_money, CAST(-214748.3648 AS smallmoney) AS t_smallmoney,
  CAST(1.5 AS real) AS t_real, CAST(3.141592653589793 AS float) AS t_float,
  CAST('2026-12-15' AS date) AS t_date, CAST('13:45:10.1234567' AS time(7)) AS t_time7,
  CAST('1753-01-01T00:00:00.003' AS datetime) AS t_datetime, CAST('2026-12-15T13:45:00' AS smalldatetime) AS t_smalldt,
  CAST('0001-01-01T00:00:00.0000001' AS datetime2(7)) AS t_dt2_min, CAST('9999-12-31T23:59:59.9999999' AS datetime2(7)) AS t_dt2_max,
  CAST('2026-12-15T13:45:10.1234567-06:00' AS datetimeoffset(7)) AS t_dto,
  CAST('abc' AS char(5)) AS t_char, CAST('Peña' AS varchar(20)) AS t_varchar,
  N'Emoji 😀 ñ 中文' AS t_nvarchar, CAST(N'x' AS nchar(3)) AS t_nchar,
  CAST(REPLICATE(CAST(N'ñ' AS nvarchar(max)), 1048576) AS nvarchar(max)) AS t_nvarchar_max_2mb,
  CAST(REPLICATE(CAST('a' AS varchar(max)), 2097152) AS varchar(max)) AS t_varchar_max_2mb,
  CAST(REPLICATE(CAST(0xAB AS varbinary(max)), 2097152) AS varbinary(max)) AS t_varbinary_max_2mb,
  CAST(0x0001FF AS binary(4)) AS t_binary, CAST(0xDEADBEEF AS varbinary(10)) AS t_varbinary,
  CAST('6F9619FF-8B86-D011-B42D-00C04FC964FF' AS uniqueidentifier) AS t_guid,
  CAST('<a b=\"1\">ñ</a>' AS xml) AS t_xml,
  CAST(42 AS sql_variant) AS t_variant_int, CAST(N'texto' AS sql_variant) AS t_variant_str,
  CAST(0x0102 AS rowversion) AS t_rowversion,
  hierarchyid::Parse('/1/2/') AS t_hierarchyid,
  geography::Point(19.43, -99.13, 4326) AS t_geography,
  geometry::STGeomFromText('LINESTRING(0 0, 1 1)', 0) AS t_geometry,
  CAST(NULL AS int) AS t_null";

pub const TYPES_2025_SQL: &str = "SELECT CAST(N'{\"a\":1,\"b\":[true,null]}' AS json) AS t_json, CAST('[1.5,2,-3]' AS vector(3)) AS t_vector";

/// Recorta un valor largo para imprimirlo.
pub fn short(s: &str) -> String {
    let n = s.chars().count();
    if n > 60 {
        format!("{}… ({} caracteres)", s.chars().take(40).collect::<String>(), n)
    } else {
        s.to_string()
    }
}

pub fn hex(b: &[u8]) -> String {
    let h: String = b.iter().take(16).map(|x| format!("{x:02X}")).collect();
    format!("0x{h}{} ({} bytes)", if b.len() > 16 { "…" } else { "" }, b.len())
}

#[tokio::main]
async fn main() {
    let c = cfg();
    let only = std::env::var("PYRO_TEST_MSSQL_ONLY").unwrap_or_default();
    println!("SQL Server en {}:{} (usuario {}, base {})", c.host, c.port, c.user, c.db);
    if std::env::var("PYRO_TEST_MSSQL_CONNECT_ONLY").is_ok() {
        println!("\n== mssql-tds 0.5: solo conexión ==");
        ms::connect_only(&c).await;
    } else {
        run_all(&c, &only).await;
    }
    let f = FAILS.load(Ordering::SeqCst);
    println!("\n{f} fallas");
    if f > 0 {
        std::process::exit(1);
    }
}

async fn run_all(c: &Cfg, only: &str) {
    if only.is_empty() || only == "tiberius" {
        println!("\n== tiberius 0.13 ==");
        tib::run(c).await;
    }
    if only.is_empty() || only == "mssql-tds" {
        println!("\n== mssql-tds 0.5 (Microsoft) ==");
        ms::run(c).await;
    }
}
