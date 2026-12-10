# Benchmarks y línea base de rendimiento — PyroStudio

Este documento define los escenarios reproducibles de rendimiento, los umbrales de regresión automatizados y la línea base medida en la Fase 5 de `docs/AUDIT_2026.md`.

---

## 1. Cómo ejecutar los benchmarks

```bash
# Backend Rust (SQLite streaming 10k filas + transferencia directa vs túnel HTTP 2k filas)
cargo test --manifest-path src-tauri/Cargo.toml db::perf_benchmarks -- --nocapture

# Motores de servidor (cuando el servidor correspondiente está disponible):
PYRO_TEST_MYSQL_URL="mysql://root:pyro@127.0.0.1:3306" cargo test --manifest-path src-tauri/Cargo.toml bench_mysql_streaming_2k -- --nocapture
PYRO_TEST_PG_URL="postgres://postgres:pyro@localhost:5432/postgres" cargo test --manifest-path src-tauri/Cargo.toml bench_postgres_streaming_2k -- --nocapture
PYRO_TEST_ORACLE_URL="pyro/PyroPass1@localhost:1521/FREEPDB1" cargo test --manifest-path src-tauri/Cargo.toml bench_oracle_streaming_2k -- --nocapture

# Frontend DataGrid (staging + generación SQL de 5,000 filas editadas y delta de memoria)
pnpm exec vitest run src/components/dataGrid/__tests__/gridPerf.bench.test.ts
```

---

## 2. Línea base medida

**Entorno de referencia:** Ubuntu 24.04 (`linux x86_64`), perfil `cargo test` (debug sin optimizar), Node.js 22 / Vitest 2.1.8, PHP 8.3.6 (túnel local).  
**Fecha:** 10 de diciembre de 2026.

| Escenario | Motor / Transporte | Dataset | Métrica principal | Tiempo / Memoria | Throughput | Umbral de regresión |
|---|---|---|---|---:|---:|---:|
| `sqlite_stream_10k` | SQLite directo (`stream_rows`) | 10,000 filas × 5 cols | TTFR / Total | **4 ms** / **194 ms** | **51,546 filas/s** | `< 2,500 ms` |
| `transfer_sqlite_direct_2k` | SQLite → SQLite directo (+ verificación) | 2,000 filas (`batch=500`) | Total | **244 ms** | **8,196 filas/s** | `< 3,000 ms` |
| `transfer_sqlite_http_tunnel_2k` | SQLite → Túnel HTTP PHP (+ verificación) | 2,000 filas (`batch=500`) | Total | **342 ms** | **5,847 filas/s** | `< 5,000 ms` |
| `grid_stage_5k` | Frontend `stagedChangesStore` | 5,000 ediciones | Stage / Gen SQL / Heap | **29.4 ms** / **41.1 ms** / **12.82 MB** | — | `< 500 ms` c/u |
| `mysql_stream_2k` | MariaDB / MySQL directo | 2,000 filas × 3 cols | TTFR / Total | *Pendiente de registro* | — | `< 5,000 ms` |
| `postgres_stream_2k` | PostgreSQL directo | 2,000 filas × 3 cols | TTFR / Total | *Pendiente de registro* | — | `< 5,000 ms` |
| `oracle_stream_2k` | Oracle directo | 2,000 filas × 3 cols | TTFR / Total | *Pendiente de registro* | — | `< 8,000 ms` |

> **Cobertura pendiente:** Falta registrar las corridas sobre **Windows**, **macOS** y los motores de servidor (**MariaDB/MySQL, PostgreSQL, Oracle**) en esta tabla. Los escenarios ya están implementados y listos para ejecutarse con las variables `PYRO_TEST_*_URL`.
