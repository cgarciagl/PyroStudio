# Matriz de capacidades y contratos de `DatabaseBackend`

Este documento registra las capacidades compartidas y las **diferencias deliberadas** entre los motores y transportes soportados por PyroStudio. Complementa la suite contractual ejecutable en `src-tauri/src/db/backend_contract.rs` y la matriz de interfaz en `src-tauri/src/db/features.rs`.

---

## 1. Contrato común de `DatabaseBackend`

| Operación / Capacidad | MariaDB / MySQL (Directo) | PostgreSQL (Directo) | Oracle (Directo) | SQLite (Local) | Túnel HTTP (PHP) |
|---|---|---|---|---|---|
| `execute_query` / `execute_batch` / `execute_script` | Sí | Sí | Sí | Sí | Sí |
| `update_cell` / `delete_row` (PK simple, compuesta o fila completa) | Sí | Sí (`ctid` sin PK) | Sí (`ROWID` sin PK) | Sí (`rowid` sin PK) | Sí |
| `execute_transaction` (lote atómico con `ROLLBACK` ante error) | Sí | Sí | Sí | Sí | Sí (por lotes de hasta 98 sentencias / 1.5 MB; reporta progreso parcial si falla un lote posterior) |
| `stream_rows` (exportación sin límite interactivo de 5,000 filas) | Cursor nativo | Cursor nativo | Cursor nativo (`FETCH_ARRAY_SIZE=500`) | Cursor nativo | Materializado por respuesta HTTP |
| `supports_transactions` (`begin_transaction` + `execute_params`) | Sí | Sí | Sí | Sí | **No** (devuelve `Err` explícito) |
| `cancel_query` (cancelación fuera de banda) | Sí (`KILL QUERY`) | Sí (`pg_cancel_backend`) | Sí (`OCI break` / `ALTER SYSTEM CANCEL SQL`) | Sí (`progress_handler`) | Sí (MySQL/PG/Oracle); **No** en SQLite (`Ok(false)`) |
| `open_pinned_session` (modo transacción manual `autocommit = 0`) | Sí | Sí | Sí | **No** (`Err(InvalidOperation)`) | **No** (`Err(InvalidOperation)`) |
| `open_snapshot_session` (volcado consistente `REPEATABLE READ` / `READ ONLY`) | Sí | Sí | Sí | **No** (`Err(InvalidOperation)`) | **No** (`Err(InvalidOperation)`) |
| `open_dedicated_session` (restauración/transferencia con estado de sesión) | Sí | Sí | Sí | Sí | **No** (`Err(InvalidOperation)`) |
| `read_only` impuesto por el servidor | Sesión / guard | `default_transaction_read_only` | `SET TRANSACTION READ ONLY` | `read_only(true)` en SQLite | Flag `readOnly=1` en el script PHP |

> **Regla contractual:** Ningún método no soportado simula éxito (`Ok`). Las operaciones de sesión y transacciones parametrizadas no soportadas devuelven `Err` explícito, y `cancel_query` sobre un `query_id` inexistente devuelve `Ok(false)`.

---

## 2. Diferencias deliberadas en `EngineFeature`

La interfaz React consulta `capabilitiesStore` (alimentado por `src-tauri/src/db/features.rs` y `capabilities.rs`) y oculta automáticamente las herramientas que no aplican al motor o a los privilegios actuales:

- **MariaDB / MySQL:** suite completa de servidor, incluidos `Events`, `StorageEngines`, `Collations`, `ColumnPosition`, `SystemVersioning`, `Partitions`, `DatabaseAgent`, `SqlDump` y `AnalyzeExecution`.
- **PostgreSQL:** esquemas mapeados al nivel de base de datos, `SqlDump` sin superusuario, `ScheduledBackups` (perfiles con copias `.sql`), `AnalyzeExecution` siempre dentro de `BEGIN ... ROLLBACK`, `SlowQueryAnalyzer` (`pg_stat_statements`), `DatabaseAgent`, `Users` (roles y privilegios en transacción). **No aplican** `Events`, `StorageEngines`, `SystemVersioning` ni `ColumnPosition`; `Partitions` queda planificado post-2.0.
- **Oracle (12.2+):** herramientas base sin privilegios elevados (`Comments`, `SqlDump`, `Routines` con paquetes, `Sequences`, `TableMaintenance`, `Partitions`, `IndexAdvisor`, `SchemaDiff`, `DatabaseReports`). Las vistas `V$` y gestión de usuarios (`Dashboard`, `HealthMonitor`, `ProcessList`, `LocksInspector`, `SlowQueryAnalyzer`, `AnalyzeExecution`, `Users`, `DatabaseManagement`) se habilitan **dinámicamente** al conectar según `SESSION_PRIVS` y acceso a vistas de catálogo. **No aplican** `Events`, `StorageEngines`, `ColumnPosition` ni `SystemVersioning`.
- **SQLite:** motor embebido en archivo local; habilita `FileBackup` (`VACUUM INTO`) y `LocksInspector`, y oculta deliberadamente las pantallas exclusivas de servidor (`Users`, `ProcessList`, `Routines`, `Events`, `Dashboard`, etc.).

---

## 3. Ejecución de la suite contractual

```bash
# SQLite directo + Túnel HTTP PHP local (si php está en PATH)
cargo test --manifest-path src-tauri/Cargo.toml backend_contract

# Con servidores reales (ejecutado también en CI):
PYRO_TEST_MYSQL_URL="mysql://root:pyro@127.0.0.1:3306" cargo test --manifest-path src-tauri/Cargo.toml mysql_direct_backend_satisfies_contract
PYRO_TEST_PG_URL="postgres://postgres:pyro@localhost:5432/postgres" cargo test --manifest-path src-tauri/Cargo.toml postgres_direct_backend_satisfies_contract
PYRO_TEST_ORACLE_URL="pyro/PyroPass1@localhost:1521/FREEPDB1" cargo test --manifest-path src-tauri/Cargo.toml oracle_direct_backend_satisfies_contract
```
