# Benchmarks y línea base de rendimiento — PyroStudio

Este documento define los escenarios reproducibles de rendimiento, los umbrales de regresión automatizados y la línea base medida en la Fase 5 de `docs/AUDIT_2026.md`.

---

## 1. Cómo ejecutar los benchmarks

```bash
# Backend Rust (streaming 10k filas + transferencia directa vs túnel HTTP 2k filas)
cargo test --manifest-path src-tauri/Cargo.toml db::perf_benchmarks -- --nocapture

# Frontend DataGrid (staging + generación SQL de 5,000 filas editadas y delta de memoria)
pnpm exec vitest run src/components/dataGrid/__tests__/gridPerf.bench.test.ts
```

---

## 2. Línea base medida

**Entorno de referencia:** Ubuntu 24.04 (`linux x86_64`), perfil `cargo test` (debug sin optimizar), Node.js 22 / Vitest 2.1.8, PHP 8.3.6 (túnel local).  
**Fecha:** 10 de diciembre de 2026.

| Escenario | Motor / Transporte | Dataset | Métrica principal | Tiempo / Memoria | Throughput | Umbral de regresión |
|---|---|---|---|---:|---:|---:|
| `sqlite_stream_10k` | SQLite directo (`stream_rows`) | 10,000 filas × 5 cols | TTFR / Total | **4 ms** / **194 ms** | **51,546 filas/s** | `< 10,000 ms` |
| `transfer_sqlite_direct_2k` | SQLite → SQLite directo (+ verificación) | 2,000 filas (`batch=500`) | Total | **244 ms** | **8,196 filas/s** | `< 15,000 ms` |
| `transfer_sqlite_http_tunnel_2k` | SQLite → Túnel HTTP PHP (+ verificación) | 2,000 filas (`batch=500`) | Total | **342 ms** | **5,847 filas/s** | `< 20,000 ms` |
| `grid_stage_5k` | Frontend `stagedChangesStore` | 5,000 ediciones | Stage / Gen SQL / Heap | **29.4 ms** / **41.1 ms** / **12.82 MB** | — | `< 2,000 ms` c/u |

> **Nota de cobertura:** Las mediciones anteriores corresponden a Linux x86_64 sobre SQLite directo, Túnel HTTP PHP y store del DataGrid. Las ejecuciones sobre Windows, macOS y motores de servidor remoto (MariaDB/MySQL, PostgreSQL, Oracle) pueden registrarse en esta misma tabla a medida que se ejecuten en sus entornos respectivos.
