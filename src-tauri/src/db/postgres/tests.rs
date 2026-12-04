//! Integration tests against a real server. They run only when
//! `PYRO_TEST_PG_URL` is set (CI sets it for its PostgreSQL service), e.g.
//! `PYRO_TEST_PG_URL=postgres://postgres:pyro@localhost/postgres cargo test postgres`.

use futures_util::TryStreamExt;
use sqlx::postgres::{PgPoolOptions, PgRow};

use super::row::{column_info, row_to_text};

async fn pool() -> Option<sqlx::PgPool> {
    let url = std::env::var("PYRO_TEST_PG_URL").ok()?;
    Some(
        PgPoolOptions::new()
            .max_connections(2)
            .connect(&url)
            .await
            .expect("no se pudo conectar a PYRO_TEST_PG_URL"),
    )
}

#[tokio::test]
async fn simple_protocol_reads_every_type_as_text() {
    let Some(pool) = pool().await else {
        eprintln!("PYRO_TEST_PG_URL no definida: se omite la prueba de PostgreSQL");
        return;
    };
    let sql = r#"
        SELECT
            42::int4 AS i,
            9007199254740993::int8 AS big,
            123456789012345678901234567890.123456789::numeric AS n,
            true AS b,
            'a''b ñ'::text AS t,
            '7c9e6679-7425-40de-944b-e07fc1f90ae7'::uuid AS u,
            '{"k": [1, 2]}'::jsonb AS j,
            ARRAY[1, 2, 3]::int4[] AS arr,
            ARRAY['x', NULL, 'y z']::text[] AS tarr,
            '2026-12-04 10:20:30.123456+00'::timestamptz AS ts,
            '1 day 02:03:04'::interval AS iv,
            '\xdeadbeef'::bytea AS bin,
            '192.168.0.1/24'::inet AS ip,
            NULL::int4 AS nothing
    "#;
    let mut conn = pool.acquire().await.unwrap();
    sqlx::raw_sql("SET TIME ZONE 'UTC'")
        .execute(&mut *conn)
        .await
        .unwrap();
    let mut stream = sqlx::raw_sql(sql).fetch_many(&mut *conn);
    let mut row = None;
    while let Some(item) = stream.try_next().await.expect("consulta fallida") {
        if let sqlx::Either::Right(found) = item {
            row = Some(found);
        }
    }
    drop(stream);
    let row = row.expect("sin filas");

    let types: Vec<String> = column_info(&row).into_iter().map(|c| c.type_name).collect();
    assert_eq!(types[0], "INT4");
    assert_eq!(types[6], "JSONB");
    assert_eq!(types[7], "INT4[]");

    let cells = row_to_text(&row).unwrap();
    let text = |i: usize| cells[i].as_deref();
    assert_eq!(text(0), Some("42"));
    assert_eq!(text(1), Some("9007199254740993"));
    assert_eq!(text(2), Some("123456789012345678901234567890.123456789"));
    assert_eq!(text(3), Some("t"));
    assert_eq!(text(4), Some("a'b ñ"));
    assert_eq!(text(5), Some("7c9e6679-7425-40de-944b-e07fc1f90ae7"));
    assert_eq!(text(6), Some(r#"{"k": [1, 2]}"#));
    assert_eq!(text(7), Some("{1,2,3}"));
    assert_eq!(text(8), Some(r#"{x,NULL,"y z"}"#));
    assert_eq!(text(9), Some("2026-12-04 10:20:30.123456+00"));
    assert_eq!(text(10), Some("1 day 02:03:04"));
    assert_eq!(text(11), Some("\\xdeadbeef"));
    assert_eq!(text(12), Some("192.168.0.1/24"));
    assert_eq!(text(13), None);
}

#[tokio::test]
async fn extended_protocol_binary_values_are_rejected_not_garbled() {
    let Some(pool) = pool().await else {
        return;
    };
    let row: PgRow = sqlx::query("SELECT 42::int4, 'hola'::text")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(super::row::cell_text(&row, 0).is_err());
    assert_eq!(
        super::row::cell_text(&row, 1).unwrap().as_deref(),
        Some("hola")
    );
}
