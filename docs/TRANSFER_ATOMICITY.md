# Atomicidad, fallos parciales y recuperación en operaciones sobre datos

Este documento define de forma explícita qué operaciones en PyroStudio son **atómicas** (todo o nada) y cuáles pueden quedar **parcialmente aplicadas** ante errores de red, permisos o restricciones del motor, así como el procedimiento seguro de reintento.

---

## 1. Operaciones atómicas (todo o nada)

| Operación | Motores / Transporte | Garantía |
|---|---|---|
| Cambios pendientes del grid (`execute_transaction`) | MariaDB/MySQL (InnoDB), PostgreSQL, Oracle, SQLite (conexión directa) | Se ejecutan dentro de una transacción (`BEGIN` / `COMMIT`). Ante cualquier error se ejecuta `ROLLBACK` y no quedan filas a medias. |
| Importación de Excel/CSV en tabla transaccional (`begin_transaction`) | MariaDB/MySQL (InnoDB), PostgreSQL, Oracle, SQLite | Cada bloque o importación usa `BackendTransaction`; un fallo dispara `ROLLBACK`. |
| Migración del Diseñador de Esquemas en PostgreSQL y SQLite | PostgreSQL, SQLite | DDL transaccional dentro de una sola transacción; si falla un `ALTER`, el esquema vuelve intacto. |
| Gestión de usuarios/roles en PostgreSQL | PostgreSQL | Cambios de rol, privilegios y membresías en una sola transacción. |
| `EXPLAIN ANALYZE` / `AnalyzeExecution` | PostgreSQL, Oracle | Ejecutado siempre en sesión aislada con `ROLLBACK` obligatorio al finalizar o ante error. |

---

## 2. Operaciones que pueden quedar parcialmente aplicadas

| Operación | Causa | Comportamiento y mitigación en PyroStudio |
|---|---|---|
| **Transferencia de datos (`run_transfer`)** | Copia múltiples tablas y objetos en lotes (`batch_size`) y DDL separado; en `continue_on_error: true` continúa con los objetos restantes. | Cada objeto informa su estado (`success`, `warning`, `error`, `skipped`). Al finalizar, la **verificación posterior (`verify_after_transfer`)** compara conteos de filas y muestra determinista por columna entre origen y destino: un fallo parcial marca `verification_status: "discrepancy"` y nunca se reporta como copia verificada. |
| **Transacciones grandes vía Túnel HTTP** | El túnel PHP agrupa como máximo 98 sentencias o 1.5 MB por petición HTTP; cada lote es una transacción independiente. | Si falla el lote `k/N`, el lote `k` ejecuta `ROLLBACK`, los lotes `1..k-1` quedan aplicados y el error informa explícitamente el índice del lote fallido y cuántas sentencias ya se aplicaron. |
| **DDL en MariaDB/MySQL y Oracle** | En MariaDB/MySQL y Oracle el DDL provoca *implicit commit* y no admite `ROLLBACK`. | El Diseñador de Esquemas aplica paso a paso e informa exactamente qué pasos se aplicaron y cuál falló. |
| **Restauración de volcado SQL (`restore`)** | Los volcados contienen DDL + múltiples lotes de `INSERT`. | Se ejecuta en sesión dedicada (`open_dedicated_session`) y reporta la sentencia exacta del fallo. |
| **Tablas no transaccionales** | Motores como MyISAM o Aria en MariaDB/MySQL no soportan `ROLLBACK`. | `table_transactionality` detecta tablas `NonTransactional` y avisa antes de operaciones masivas. |

---

## 3. Reintento seguro sin duplicación de datos

Ante un corte de conexión o discrepancia detectada en una transferencia:

1. **Con `drop_existing: true` (Estructura + Datos):** recrea las tablas en destino desde cero antes de copiar. Es idempotente y nunca duplica filas.
2. **Con `truncate_before_insert: true` (Solo Datos o Estructura + Datos):** vacía la tabla destino antes de insertar el conjunto completo de origen. Evita filas duplicadas en reintentos.
3. **Sin truncar ni recrear:** si una tabla ya tenía filas de un intento previo y no tiene PK que rechace duplicados, reejecutar *Solo Datos* puede duplicar registros; el asistente muestra la verificación final con el desajuste de conteo (`source_rows != target_rows`) para hacerlo visible de inmediato.
