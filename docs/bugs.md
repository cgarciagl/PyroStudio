# Registro de Bugs — PyroStudio

> [!IMPORTANT]
> **Reglas de trabajo para este documento:**
> 1. **Trabajar siempre directamente en la rama `main`.** No crear ramas nuevas para corregir estos bugs.
> 2. **Marcar los bugs resueltos** cambiando `- [ ]` por `- [x]` conforme se vayan corrigiendo (puedes añadir brevemente la fecha, commit o prueba agregada).

**Fecha de auditoría:** 2026-12-03  
**Total:** 68 ítems verificados (**7 Críticos**, **24 Altos**, **31 Medios**, **6 Bajos**)

### Línea base de verificaciones al momento de la auditoría
- `pnpm test` (Vitest): 98 archivos / 547 pruebas OK
- `pnpm exec tsc --noEmit`: 0 errores
- `cargo check --manifest-path src-tauri/Cargo.toml`: OK
- `cargo fmt --check --manifest-path src-tauri/Cargo.toml`: OK
- `cargo test --manifest-path src-tauri/Cargo.toml`: 436 pruebas OK (1 ignorada)
- `cargo clippy --manifest-path src-tauri/Cargo.toml -- -W clippy::all`: 0 errores (6 advertencias menores)
- `pnpm run version:check`: OK (`1.5.0`)

---

## Críticos (7)

- [x] **#1 — Bypass total de Modo Solo Lectura y Safe Mode (Producción) en SQLite**
  - **Ubicación:** `src-tauri/src/db/safe_mode.rs:46-57,83-86,115-120` (`is_line_comment_start`, `tokenize_sql_for_engine`), `src-tauri/src/db/read_only.rs:88-100` (`ensure_read_only_sql_for_engine`), `src-tauri/src/db/safe_mode_gate.rs:84-110` (`enforce_for_engine`), `src-tauri/src/db/sqlite/connect.rs:81-86` (`open_pool_with`), `src-tauri/src/db/sqlite/backend.rs:329-337` (`run_query`), `src-tauri/src/db/sqlx_support.rs:30-73` (`collect_first_result_set`), `src-tauri/src/db/service.rs:72-81` (`execute_script`)
  - **Causa raíz:** `is_line_comment_start` aplica la regla de MySQL (`--` solo inicia comentario si va seguido de espacio/control/EOF) incluso para `DbEngine::Sqlite`, donde `--` siempre inicia comentario. Además, `open_pool_with` no usa `.read_only(true)` (`SQLITE_OPEN_READONLY`) sino `PRAGMA query_only = ON`, desactivable en runtime.
  - **Impacto / Reproducción:** Una consulta como `SELECT 1 --'\n; PRAGMA query_only = OFF; DROP TABLE users; --'` se interpreta como un `SELECT` con un literal de cadena y pasa tanto Modo Solo Lectura como Safe Mode en Producción, ejecutando el `DROP TABLE`.

- [x] **#2 — Seleccionar cualquier perfil guardado sin túnel HTTP borra toda su configuración TLS y SSH**
  - **Ubicación:** `src/components/connection/useConnectionForm.ts:194-282` (`selectProfile`), `src/components/connection/useConnectionForm.ts:288-321` (`resetFormToNew`)
  - **Causa raíz:** `selectProfile` carga `profile.tls` y `profile.ssh_tunnel` en las líneas 194–206, pero en el `else` de túnel HTTP (líneas 264–276) reinicia incondicionalmente todos los estados de TLS y SSH a valores desactivados/vacíos. Además, `resetFormToNew` nunca limpia los estados de TLS ni SSH.
  - **Impacto / Reproducción:** Al seleccionar un perfil Direct+TLS o con túnel SSH en `ConnectionModal`, todos sus ajustes TLS/SSH se borran en silencio; conectar o guardar degrada la conexión y sobrescribe el perfil sin TLS/SSH. A la inversa, crear una nueva conexión tras ver un perfil con túnel HTTP filtra su configuración TLS/SSH al nuevo perfil.

- [x] **#3 — Exportación e importación de paquetes `.pyrows` rota para cualquier workspace real con conexiones**
  - **Ubicación:** `src-tauri/src/workspace/package.rs:42-46,111-115,135-140` (`export_package`, `import_package`, `sanitized_connection`), vs `src-tauri/src/workspace/repository.rs:307-334` (`connection_file_bytes`, `parse_connection_file`)
  - **Causa raíz:** `repository::save_connection` guarda `connections/<id>.json` envuelto en `{"formatVersion": 1, "connection": {...}}`, pero `package.rs::sanitized_connection` pasa el JSON externo directamente a `repository::sanitize_connection(&value)` (que espera `id`, `name`, `host`, etc. en el nivel raíz) y escribe JSON sin envoltorio.
  - **Impacto / Reproducción:** Exportar cualquier workspace real con al menos una conexión falla con `"falta id de conexión"`. Si se importa un paquete con conexiones sin envolver, `parse_connection_file` rechaza cada conexión con `"falta formatVersion"`.

- [x] **#4 — Point-in-Time Restore omite silenciosamente el 100% de los eventos incrementales del binlog**
  - **Ubicación:** `src-tauri/src/db/backup/binlog.rs:441-497,474-488` (`execute_binlog_backup`), `src-tauri/src/db/backup/binlog.rs:601-606` (`execute_point_in_time_restore`)
  - **Causa raíz:** `execute_binlog_backup` antepone `-- EVENT: ...` antes de cada sentencia; `split_sql_statements` conserva los comentarios iniciales pegados a la sentencia y la línea 604 ejecuta `if trimmed.is_empty() || trimmed.starts_with("--") { continue; }`. Además, solo comenta la primera línea de `info` multilínea, no filtra `SHOW BINLOG EVENTS` por `options.database` y no se detiene en `chain.current_pos`.
  - **Impacto / Reproducción:** Todo `execute_point_in_time_restore` con incrementales de binlog omite todas las sentencias incrementales y reporta éxito, perdiendo silenciosamente los cambios incrementales.

- [x] **#5 — `disable_foreign_keys` no tiene efecto alguno en SQL Restore, Directory Restore ni Data Transfer**
  - **Ubicación:** `src-tauri/src/db/restore.rs:316-328,388,399-424` (`execute_sql_restore`), `src-tauri/src/db/backup/restore.rs:135-143,174-180,284,377-385` (`execute_directory_restore`), `src-tauri/src/db/transfer.rs:916-954` (`set_foreign_keys_enabled`, `run_transfer`), `src-tauri/src/db/mysql/backend.rs:149-151`, `src-tauri/src/db/sql_utils.rs:116-118`
  - **Causa raíz:** Los tres flujos ejecutan `SET FOREIGN_KEY_CHECKS = 0` mediante `backend.execute_query(...)` sobre el pool sin fijar sesión. Como `statement_alters_session_state` detecta `SET`/`PRAGMA`/`LOCK`, `DirectBackend` llama `conn.close_on_drop()` y destruye la conexión de inmediato; en `TunnelBackend` cada HTTP es una conexión distinta; en SQLite `SET FOREIGN_KEY_CHECKS` falla y se descarta con `let _ =`.
  - **Impacto / Reproducción:** Restaurar o transferir esquemas con claves foráneas circulares o tablas ordenadas antes que sus tablas padre falla por violaciones de FK aunque `disable_foreign_keys = true`.

- [x] **#6 — Path traversal y crash de escritura en backups estructurados mediante nombres de tabla**
  - **Ubicación:** `src-tauri/src/db/backup/engine.rs:539,560,814-817` (`execute_backup`)
  - **Causa raíz:** `tbl.name` se interpola directamente en `schema/{tbl.name}.sql` y `data/{tbl.name}.{:05}.{ext}` unido a `target_dir` sin sanitizar separadores ni validar contención con `resolve_contained_path`.
  - **Impacto / Reproducción:** Tablas con `..` o `/` escriben fuera de `target_dir`; nombres válidos en MySQL con `/`, `\`, `:` o `*` fallan en Windows o rompen `verify_backup` / `execute_directory_restore`.

- [x] **#7 — Importación SQLite en modo `AppendUpdate` (upsert) siempre falla con error de sintaxis**
  - **Ubicación:** `src-tauri/src/db/dialect.rs:206-213` (`SqliteDialect::upsert_suffix`), `src-tauri/src/excel/importer.rs:1741-1743` (`build_insert_query`)
  - **Causa raíz:** `SqliteDialect::upsert_suffix` genera `ON CONFLICT DO UPDATE SET "col" = excluded."col"` sin especificar las columnas objetivo del conflicto (`ON CONFLICT (pk_cols)`), lo cual es inválido en SQLite.
  - **Impacto / Reproducción:** Toda importación Excel/CSV/JSON en modo `AppendUpdate` sobre SQLite falla inmediatamente con error de sintaxis SQLite.

---

## Altos (24)

### Backend Rust
- [x] **#8 — Renombrar una consulta guardada cambiando solo mayúsculas/minúsculas borra el archivo `.sql` en Windows y macOS**  
  - **Resuelto:** `save_query` compara rutas canónicas/mismo archivo antes de eliminar el anterior en `query_files.rs`.
  - **Ubicación:** `src-tauri/src/workspace/query_files.rs:377-380,488-497` (`target_path`, `save_query`)
  - **Causa raíz:** `atomic_write` sobrescribe el archivo existente en sistemas de archivos insensibles a mayúsculas (NTFS/APFS), pero luego `if old != target` (comparación sensible) resulta `true` y ejecuta `fs::remove_file(&old)`, eliminando el archivo recién guardado.
  - **Impacto / Reproducción:** Cambiar solo la capitalización del título, categoría o carpeta de una consulta guardada en Windows/macOS elimina permanentemente el `.sql` del disco.

- [x] **#9 — `AnthropicProvider::complete` rompe turnos multi-tool del agente y duplica salidas de herramientas**  
  - **Resuelto:** `build_anthropic_messages` agrupa `tool_result` consecutivos en un único mensaje `user` sin bloque `text` duplicado; test añadido.
  - **Ubicación:** `src-tauri/src/db/ai/anthropic.rs:50-88` (`AnthropicProvider::complete`), `src-tauri/src/db/ai/agent.rs:429-459` (`run_database_agent`)
  - **Causa raíz:** Emite un mensaje `user` separado por cada `AiMessageRole::Tool` en vez de agrupar todos los `tool_result` del turno en un único mensaje `user`, y además emite un bloque `text` antes de `tool_result` duplicando la salida.
  - **Impacto / Reproducción:** El Agente de BD con Anthropic falla con HTTP 400 cuando Claude invoca 2 o más herramientas en un turno, y duplica payloads incluso en turnos de una herramienta.

- [x] **#10 — Túnel HTTP de SQLite: función indefinida `pyro_stream_flush()` y paquetes de error truncados a 24 bytes**  
  - **Resuelto:** Reemplazada llamada inexistente `pyro_stream_flush()` y corregidos encabezados de error en `tunnel/pyro_tunnel_sqlite.php` incluyendo `num_rows` y `\x00`.
  - **Ubicación:** `tunnel/pyro_tunnel_sqlite.php:631-638,656-678`, `src-tauri/src/db/tunnel.rs:745-754,1020-1036` (`parse_query_batch`, `skip_result`)
  - **Causa raíz:** Las líneas 663 y 675 llaman a `pyro_stream_flush()`, función inexistente (Fatal Error en PHP). Además, las líneas 632–636, 657–661 y 669–673 emiten encabezados de 24 bytes omitiendo `num_rows` (`pyro_pack_u32(0)`) y el `\x00` final.
  - **Impacto / Reproducción:** En modo stream, exceder 4 MiB o usar `ATTACH`/`DETACH` restringido provoca Fatal Error PHP y corrompe la respuesta; en modo normal, `tunnel.rs` interpreta el texto del error como `num_rows` y devuelve `"Respuesta fuera de límites"`.

- [x] **#11 — Contaminación de esquema y estado de sesión en conexiones del pool de `DirectBackend` MySQL**  
  - **Resuelto:** `statement_alters_session_state` inspecciona sentencias multi-statement y se cierran las conexiones con estado no restaurable (`SET @var`, `SET SESSION`, tablas temporales). El esquema activo ya no obliga a cerrar la conexión: `DirectBackend::acquire_scoped` restaura la base por defecto (o reemplaza la conexión si no hay) antes de cualquier operación sin `database`.
  - **Corrección posterior (revisión de 9999b77):** la primera versión cerraba toda conexión que recibía `database`, lo que desactivaba el pool (reconexión TCP/TLS/SSH por cada consulta).
  - **Ubicación:** `src-tauri/src/db/mysql/backend.rs:142-151,166-196,222-228,252-258,280-290,307-322,583-590`, `src-tauri/src/db/sql_utils.rs:87-126` (`statement_alters_session_state`)
  - **Causa raíz:** Varios métodos ejecutan `USE <db>` y `SET SESSION net_read_timeout / net_write_timeout` sobre conexiones del pool sin cerrarlas ni restaurar el esquema al devolverlas. Además, `statement_alters_session_state` solo inspecciona `words.first()`.
  - **Impacto / Reproducción:** Consultas con `database = None` o scripts multi-sentencia (`SELECT 1; USE otra_db;`) pueden heredar una conexión contaminada y leer/modificar la base de datos equivocada.

- [x] **#12 — `split_sql_statements_for_engine` trata `\` como carácter de escape en SQLite, corrompiendo scripts y restores**  
  - **Resuelto:** `split_sql_statements_for_engine` solo trata `\` como escape en MySQL/MariaDB y `execute_sql_restore` usa `backend.engine()`.
  - **Ubicación:** `src-tauri/src/db/restore.rs:97-110,331` (`split_sql_statements_for_engine`, `execute_sql_restore`)
  - **Causa raíz:** Trata `\` dentro de comillas como escape sin importar el motor (en SQLite `\` es literal), y `execute_sql_restore` línea 331 llama a `split_sql_statements` (hardcodeado a `MySql`) en lugar de usar `backend.engine()`.
  - **Impacto / Reproducción:** Cadenas SQLite terminadas en barra invertida (p. ej. rutas Windows `'C:\'`) invierten el estado de comillas y corrompen la división de sentencias.

- [x] **#13 — Pérdida silenciosa de precisión en enteros de 64 bits (> 999,999,999,999,999) en exportación Excel y CSV**  
  - **Resuelto:** `json_export_cell` delega en `ExportCell::integer`/`unsigned` preservando enteros > 15 dígitos como texto exacto.
  - **Ubicación:** `src-tauri/src/db/backend.rs:409-422` (`json_export_cell`), `src-tauri/src/excel/exporter.rs:167` (`forward_keyset_rows`)
  - **Causa raíz:** A diferencia de `ExportCell::integer`/`unsigned` (que emiten texto por encima de `EXACT_INTEGER_LIMIT`), `json_export_cell` convierte `i64`/`u64` incondicionalmente a `f64`.
  - **Impacto / Reproducción:** Exportar tablas con `BIGINT` > 15 dígitos (IDs Snowflake, cuentas, etc.) redondea silenciosamente los dígitos menos significativos en `.xlsx` y `.csv`.

- [x] **#14 — Exportación keyset en SQLite usa escape y sintaxis hex de MySQL**  
  - **Resuelto:** `build_chunk_query_with_select_dialect` usa el dialecto del motor (identificadores, escape `''` y hex `X'...'` en SQLite).
  - **Ubicación:** `src-tauri/src/excel/exporter.rs:64,102-112` (`forward_keyset_rows`), `src-tauri/src/db/sql_dump.rs:198-250` (`build_chunk_query_with_select`)
  - **Causa raíz:** `build_chunk_query_with_select` hardcodea comillas invertidas de MySQL y `format_sql_value_typed` (`\'` y `0x...` en lugar de `''` y `X'...'` de SQLite).
  - **Impacto / Reproducción:** Exportar tablas SQLite con >4,000 filas y PK `TEXT` con `'` o `\` o PK `BLOB` falla con error de sintaxis o salta/duplica filas.

- [x] **#15 — Data Transfer corrompe columnas `BLOB`/`BINARY`/`VARBINARY`/`BIT` a texto ASCII literal `'0x...'`**  
  - **Resuelto:** `format_value_for_target` detecta tipos binarios/bit y emite literales hex del dialecto destino en lugar de cadenas `'0x...'`.
  - **Corrección posterior (revisión de 9999b77):** la proyección `HEX(col)` usa el alias `__pyro_hex_N`; con `AS col`, `ORDER BY <pk>` ordenaba por la expresión y perdía el índice (filesort completo por lote en PKs `BINARY(16)`).
  - **Ubicación:** `src-tauri/src/db/transfer.rs:1521-1569` (`transfer_table_rows`, `format_value_for_target`)
  - **Causa raíz:** `transfer_table_rows` obtiene filas vía `source.execute_query` (que codifica binarios como strings `"0x..."`) y `format_value_for_target` los envuelve con `dialect.string_literal(s)`.
  - **Impacto / Reproducción:** Transferir tablas con columnas binarias inserta texto ASCII `'0xABCD...'` en el destino, corrompiendo los datos binarios.

- [x] **#16 — Inyección SQL en importación Excel/CSV por túnel HTTP al crear tabla nueva**  
  - **Resuelto:** Ruta de túnel HTTP reutiliza `create_new_table` con validación `is_safe_ddl_token`/`is_safe_column_type`.
  - **Ubicación:** `src-tauri/src/excel/importer.rs:1979-2028` (`import_excel`, ruta fallback no transaccional)
  - **Causa raíz:** A diferencia de `create_new_table`, la ruta de túnel HTTP interpola `col.data_type`, `new_tbl.engine` y `new_tbl.collation` directamente en `CREATE TABLE` sin validar con `is_safe_ddl_token`/`is_safe_column_type`.
  - **Impacto / Reproducción:** Campos manipulados en `new_table_config` permiten inyección SQL arbitraria en conexiones por túnel HTTP.

- [x] **#17 — Deadlock en Data Compare al comparar dos tablas de la misma conexión**  
  - **Resuelto:** `compare_table_data` detecta `same_backend` y adquiere un único permiso de `background_semaphore`; test añadido.
  - **Ubicación:** `src-tauri/src/db/data_compare.rs:403-404` (`compare_table_data`)
  - **Causa raíz:** Hace `await` secuencial a `source_backend.acquire_background_slot()` y `target_backend.acquire_background_slot()` sobre el mismo `background_semaphore` cuando ambas tablas están en la misma conexión.
  - **Impacto / Reproducción:** Si `max_background_tasks == 1` o solo queda 1 permiso disponible, el segundo `acquire` se bloquea indefinidamente reteniendo el primer permiso.

- [x] **#18 — Valor de texto literal `"NULL"` se corrompe a SQL `NULL` en edición, borrado y filtros de fila**  
  - **Resuelto:** Eliminada la coerción de texto `"NULL"` a SQL NULL (dialect, param_query, mysql/row); solo `Value::Null` es NULL.
  - **Ubicación:** `src-tauri/src/db/dialect.rs:62-71` (`Dialect::value_literal`), `src-tauri/src/db/row_filter.rs:62-67,121-136` (`literal_row_filter`, `row_filter_clause`), `src-tauri/src/db/param_query.rs:30` (`SqlParam::from_json`), `src-tauri/src/db/mysql/row.rs:204` (`bind_json_value`), `src-tauri/src/db/backend.rs:514-515`
  - **Causa raíz:** `Value::String("NULL")` / `"Null"` se convierte a SQL `NULL` al enlazar parámetros o generar literales, mientras `condition.value.is_null()` es `false`.
  - **Impacto / Reproducción:** Editar o borrar filas cuya clave contiene el texto literal `"NULL"` emite `WHERE col = NULL` (afecta 0 filas); en túnel HTTP escribir `"Null"` en una celda guarda SQL `NULL`.

### Frontend (DataGrid, QueryEditor, Stores, UI y Modales)
- [x] **#19 — Confirmar cualquier `showConfirm` también dispara `onCancel`, y cierra diálogos encadenados**  
  - **Resuelto:** `App.tsx` marca la confirmación con ref: no dispara `onCancel` y cierra el diálogo antes de `onConfirm` (diálogos encadenados sobreviven).
  - **Corrección posterior (revisión de 9999b77):** el ref se reinicia aunque `onConfirm` lance una excepción; antes el siguiente «Cancelar» quedaba anulado.
  - **Ubicación:** `src/components/ConfirmModal.tsx:79-89`, `src/App.tsx:1368-1401`, `src/stores/uiStore.ts:644-670` (`showConfirm`)
  - **Causa raíz:** El botón Confirmar de `ConfirmModal` llama `onConfirm?.()` y luego siempre `onClose()`, que `App.tsx` y `uiStore.ts` enlazan a `onCancel`. Además `App.tsx:1392` llama `closeDialog()` después de `activeDialog.onConfirm()`.
  - **Impacto / Reproducción:** En conflictos de guardado (`FavoritesModal.tsx:277-278`, `useSavedQueryLink.ts:65-66`), pulsar «Sobrescribir» ejecuta sobrescritura y copia duplicada a la vez; si `onConfirm` abre otro diálogo, este se cierra al instante.

- [x] **#20 — Triggers existentes con nombre `trg_*` se abren como nuevos y se sobrescriben con plantilla al guardar**  
  - **Resuelto:** `isNew` solo para `trg_nuevo_trigger`/`nuevo_trigger` o plantilla con tabla inicial.
  - **Ubicación:** `src/components/TriggerEditorTab.tsx:42,50-52,62-68,186`
  - **Causa raíz:** La línea 42 evalúa `triggerName.startsWith("trg_")` como `isNew = true` (incluyendo la propia convención de nombres de PyroStudio en `App.tsx:691`), manteniendo `originalName = triggerName`.
  - **Impacto / Reproducción:** Abrir un trigger existente `trg_*` omite cargar su definición real, muestra la plantilla de ejemplo y al guardar elimina y reemplaza el trigger real.

- [x] **#21 — Crear una nueva Rutina falla inmediatamente con error de BD en lugar de cargar la plantilla**  
  - **Resuelto:** `isNew` reconoce `sp_nuevo_procedimiento`/`fn_nueva_funcion`.
  - **Ubicación:** `src/components/RoutineEditorTab.tsx:45`, `src/App.tsx:672-687` (`handleOpenCreateRoutine`)
  - **Causa raíz:** `App.tsx` abre la pestaña con `sp_nuevo_procedimiento` / `fn_nueva_funcion`, pero `RoutineEditorTab.tsx:45` comprueba `nuevo_procedimiento` / `nueva_funcion` (sin prefijos `sp_`/`fn_`).
  - **Impacto / Reproducción:** Al pulsar «Nuevo Procedimiento» o «Nueva Función», `isNew` es `false`, intenta consultar el DDL en la BD y falla dejando el editor vacío.

- [x] **#22 — El modal de Backup/Restore se reinicia y expulsa al usuario a la pestaña Backup al terminar cualquier Restore**  
  - **Resuelto:** `databases`/`selectedDatabase` fuera de deps del efecto de init; efecto aparte rellena solo el default.
  - **Ubicación:** `src/components/backupRestore/useBackupRestoreState.ts:147-195`, `src/components/backupRestore/useRestoreActions.ts:88-93,127-132,164-170`
  - **Causa raíz:** El `useEffect` de inicialización incluye `databases` en sus dependencias. Al completar un restore, `loadDatabases()` actualiza `databases` y re-ejecuta el efecto mientras el modal sigue abierto, limpiando el resumen y volviendo a `"backup"`.
  - **Impacto / Reproducción:** Impide ver el resumen de restauración tras completar un restore SQL, de directorio o Point-in-Time.

- [x] **#23 — Columnas duplicadas en resultados de `JOIN` muestran/copian datos incorrectos y se pierden al guardar layout**  
  - **Resuelto:** Mapeo por ordinal de duplicados (`resolveRawColIndex`), `mergeColumnOrder` multiconjunto, ids únicos en columnas; tests añadidos.
  - **Corrección posterior (revisión de 9999b77):** `buildGridColumns` lee el ancho por id (`id#2`), igual que lo guarda `useColumnLayout`; antes el ancho de la segunda columna duplicada no se conservaba.
  - **Ubicación:** `src/components/dataGrid/selection.ts:15-25,93-97` (`resolveRawColIndex`, `buildSelectedDataMatrix`), `src/components/dataGrid/gridRows.ts:18-52` (`buildGridColumns`), `src/components/dataGrid/layout.ts:54-58` (`mergeColumnOrder`), `src/components/dataGrid/useColumnLayout.ts:24-38`
  - **Causa raíz:** Uso de `rawColumns.indexOf(colName)` (siempre devuelve la primera ocurrencia) y `mergeColumnOrder` filtrando por nombres no únicos en la clave compartida `pyro_grid_layout_${db}_query_results`.
  - **Impacto / Reproducción:** Consultas `JOIN` con columnas homónimas (`id`, `created_at`) muestran o copian los valores de la primera tabla en ambas columnas o ocultan las columnas duplicadas.

- [x] **#24 — `rowKeyOf` cachea permanentemente claves `row:N` si las filas llegan antes que la metadata de PK**  
  - **Resuelto:** `rowKeyOf` recalcula claves provisionales `row:N` al llegar PKs; `useTableKeys` limpia PK al cambiar de tabla; tests añadidos.
  - **Corrección posterior (revisión de 9999b77):** si el PK no está en las columnas del resultado (`SELECT name FROM users`) la clave provisional se conserva; antes se generaba una clave `row:N` nueva en cada llamada.
  - **Ubicación:** `src/components/dataGrid/rowIdentity.ts:17-36` (`rowKeyOf`), `src/components/dataGrid/useCellContent.ts:49-51`, `src/components/dataGrid/useTableKeys.ts:77-106`
  - **Causa raíz:** Si los datos se renderizan antes de resolver las PKs, `rowKeyOf` guarda `"row:N"` en un `WeakMap` y nunca lo recalcula cuando llegan las PKs. Además `useTableKeys` no limpia `fetchedPkColumns` al cambiar a una tabla sin PK.
  - **Impacto / Reproducción:** Rompe el resaltado de cambios en staging y genera entradas duplicadas en `stagedChangesStore` (emitiendo `UPDATE` conflictivos) tras ordenar/paginar/recargar.

- [x] **#25 — `targetTableOverride` / `targetPkOverride` nunca se reinician al ejecutar nuevas consultas o cambiar de result set**  
  - **Resuelto:** `useEditableTarget` limpia `targetTableOverride` y `targetPkOverride` cuando cambia la identidad del result set visible (SQL + índice de sentencia).
  - **Corrección posterior (revisión de 9999b77):** la primera versión dependía del objeto `result`, así que Aplicar/Descartar (que vuelven a ejecutar la consulta) borraban el override configurado por el usuario. Test en `useEditableTarget.test.tsx`.
  - **Ubicación:** `src/components/queryEditor/useEditableTarget.ts:20-27` (`useEditableTarget`)
  - **Causa raíz:** `targetTableOverride` y `targetPkOverride` no tienen un efecto que los limpie cuando cambian `sql` o `result`.
  - **Impacto / Reproducción:** Editar celdas tras cambiar de consulta o de pestaña de resultados puede generar `UPDATE` contra la tabla anterior si comparten nombres de columna/PK.

- [x] **#26 — Scroll infinito entra en deadlock permanente si `loadData` interrumpe `fetchNextChunk`, y duplica bloques en scroll rápido**  
  - **Resuelto:** `loadData` reinicia `isLoadingMore` y ref de reentrada síncrona en `useTableDataLoader`.
  - **Ubicación:** `src/components/dataGrid/useTableDataLoader.ts:72-92,204-241,258-270` (`loadData`, `fetchNextChunk`, `handleVisibleRegionChanged`)
  - **Causa raíz:** `loadData` incrementa `activeFetchIdRef.current` sin resetear `isLoadingMore`, impidiendo que el `finally` de `fetchNextChunk` lo ponga en `false`. La guarda de reentrada usa estado React en lugar de `ref`.
  - **Impacto / Reproducción:** Ordenar/filtrar durante una carga de scroll infinito bloquea futuras cargas; hacer scroll rápido duplica bloques de 500 filas.

- [x] **#27 — Cambiar de sub-pestaña desmonta `DataGridCanvas` y limpia `usePendingChangesStore`, saltándose la advertencia de cambios sin guardar**  
  - **Resuelto:** `useStagedTableChanges` no limpia `usePendingChangesStore` en el desmontaje cuando siguen existiendo cambios pendientes en `stagedChangesStore`.
  - **Ubicación:** `src/components/dataGrid/useStagedTableChanges.ts:30-38`, `src/components/TableViewer.tsx:405-416`, `src/components/QueryEditorTab.tsx:1355-1412`
  - **Causa raíz:** El cleanup de desmontaje de `useStagedTableChanges` limpia `usePendingChangesStore` para `tabId`, y tanto `TableViewer` como `QueryEditorTab` desmontan `DataGridCanvas` al cambiar a Estructura/DDL/Gráfico/Plan.
  - **Impacto / Reproducción:** Cerrar la pestaña o ventana estando en otra sub-pestaña omite el aviso de cambios sin guardar y deja cambios huérfanos.

- [x] **#28 — Conflicto de `Ctrl+S` en Modo Consulta: aplica cambios del grid Y guarda la consulta a la vez**  
  - **Resuelto:** `dispatchGridKeyDown` llama `e.stopPropagation()` y `QueryEditorTab` ignora eventos con `e.defaultPrevented`; tests en `keyboard.test.ts`.
  - **Ubicación:** `src/components/dataGrid/keyboard.ts:45-63` (`dispatchGridKeyDown`), `src/components/DataGridCanvas.tsx:533-552,623`, `src/components/QueryEditorTab.tsx:934-980,1041`
  - **Causa raíz:** `dispatchGridKeyDown` no llama `e.stopPropagation()` y `QueryEditorTab` no comprueba `e.defaultPrevented`.
  - **Impacto / Reproducción:** Pulsar `Ctrl+S` con el foco en el grid de resultados ejecuta la transacción SQL pendiente y simultáneamente guarda la consulta o abre el modal de Favoritos.

- [x] **#29 — XSS almacenado en la exportación HTML del Health Report**  
  - **Resuelto:** Escapado HTML en todos los campos interpolados de `exportHealthReportHtml`; tests en `diagnosticExport.test.ts`.
  - **Corrección posterior (revisión de 9999b77):** el script SQL del Index Advisor ya no aplica `escapeHtml` (dejaba `&amp;` en el comentario); en su lugar se eliminan saltos de línea del nombre de BD en el comentario.
  - **Ubicación:** `src/services/diagnosticExport.ts:29-109` (`exportHealthReportHtml`)
  - **Causa raíz:** Interpola `database_name`, `server_version` y todos los campos de `issues` directamente en HTML sin escapar caracteres especiales.
  - **Impacto / Reproducción:** Nombres de BD/tablas o valores con `<img src=x onerror=...>` ejecutan JavaScript al abrir el `.html` exportado.

- [x] **#30 — Fuga de caché `explainCache` entre conexiones distintas**  
  - **Resuelto:** `explainCache.clear()` invalida caché y `inFlight` con contador `epoch` al conectar, desconectar y limpiar esquema.
  - **Ubicación:** `src/services/explainCache.ts:34-38,151-154` (`buildExplainCacheKey`, `clear`), `src/stores/connectionStore.ts:58-83,105-117`, `src/stores/schemaStore.ts:199-214`
  - **Causa raíz:** La clave solo usa `${normDb}::${normSql}` sin identificador de conexión, y `explainCache.clear()` nunca se invoca al conectar, desconectar o limpiar esquema.
  - **Impacto / Reproducción:** Al cambiar de servidor dentro de 60 s con el mismo nombre de BD y consulta, se muestra el plan `EXPLAIN` del servidor anterior.

- [x] **#31 — Race condition en `schemaStore.loadSchemaObjects` contamina la nueva conexión**  
  - **Resuelto:** Contador de generación en `schemaSession.ts` invalida respuestas en vuelo tras `clearSchema()`; tests en `schemaSessionRace.test.ts`.
  - **Corrección posterior (revisión de 9999b77):** la deduplicación solo reutiliza cargas de la sesión actual y cada carga limpia únicamente su propia entrada. Antes, una carga en curso durante `connect()` (p. ej. cambio de transporte) quedaba para siempre en `inFlightSchemaLoads` y bloqueaba la base con el spinner activo.
  - **Ubicación:** `src/stores/schemaStore.ts:120-172,199-214` (`loadSchemaObjects`, `clearSchema`)
  - **Causa raíz:** `clearSchema()` limpia el mapa de deduplicación pero no invalida promesas en vuelo mediante un contador de generación/sesión.
  - **Impacto / Reproducción:** Si una carga lenta del Servidor A termina después de conectar al Servidor B, sobrescribe `tables`, `routines`, `triggers`, `sequences`, `events` y `completionSchemas` del Servidor B.

---

## Estado final

**Fecha:** 2026-12-03. Los 68 ítems están resueltos (`- [x]`). Medios y bajos (#32–#68) se corrigieron en tres commits (`797aed8` backend, `4987353` frontend y `eeb3326` bajos), cada uno con pruebas de regresión.

Verificación final:
- `pnpm test` (Vitest): 105 archivos / 582 pruebas OK
- `pnpm exec tsc --noEmit`: 0 errores
- `cargo fmt --check`: OK
- `cargo test`: 468 pruebas OK (1 ignorada)
- Comprobaciones adicionales contra servidores reales: MariaDB 10.11 (pool de conexiones #11, orden de PK `BIT` #45, decodificación de `TIME` #63) y el túnel PHP de SQLite con `php -S` (`continueOnError`, #37).

---

### Segunda revisión (2026-12-03)

Revisión de todas las correcciones; se encontraron y corrigieron cuatro problemas introducidos por ellas:
- **#51 — rendimiento:** la detección de `DELIMITER` volvía a recorrer la sentencia desde su inicio en cada palabra que empieza por «d» (cuadrático: un INSERT de 720 KB tardaba ~18 s frente a 9 ms antes). Ahora se comprueba en O(1); test de rendimiento añadido.
- **#51 — refresco de esquema:** `isDdlQuery` no reconocía una sentencia envuelta en `DELIMITER`, así que crear un trigger o rutina en modo sentencia no refrescaba la barra lateral.
- **#37 — streaming:** `skip_result` daba por terminado el lote en el primer paquete de error, así que con `continueOnError` se perdían el progreso, las duraciones y, ante un timeout, resultados válidos posteriores. Ahora solo decide el delimitador `\x00`.
- **#57 — Escape:** un listener propio de Escape en `window` cerraba el modal de Backup/Restore cuando el Escape iba dirigido al diálogo de confirmación de Restore. Se eliminó; `<Modal>` ya atiende Escape solo en el diálogo superior.

Limitación conocida (#11): si se elimina la base de datos por defecto del perfil durante la sesión, las operaciones sin base de datos fallan al intentar restaurarla; las conexiones nuevas tampoco podrían abrirse con esa base, así que hay que reconectar.

---

## Revisión del commit `9999b77` (bugs #8–#31)

**Fecha:** 2026-12-03. Se revisó el commit que resolvió los 24 bugs altos: 16 correcciones eran correctas, 4 introducían regresiones (#11, #24, #25, #31) y 4 tenían detalles menores (#15, #19, #23, #29). Todas quedaron corregidas (ver «Corrección posterior» en cada bug) junto con dos warnings de compilación nuevos (`quote_identifier` sin usar en `sql_dump.rs`, `new_tbl` sin usar en `importer.rs`).

Verificación tras las correcciones:
- `pnpm test` (Vitest): 101 archivos / 560 pruebas OK
- `pnpm exec tsc --noEmit`: 0 errores
- `cargo fmt --check`: OK
- `cargo test --lib`: 450 pruebas OK (1 ignorada)

---

## Medios (31)

### Backend Rust
- [x] **#32 — Panic por frontera UTF-8 en `db::user::find_top_level`**  
  - **Resuelto:** `find_top_level` compara bytes (`upper.as_bytes()[i..]`) en lugar de rebanar el `&str`; test con identificadores no ASCII.
  - **Ubicación:** `src-tauri/src/db/user.rs:391-418` (`find_top_level`)
  - **Causa raíz:** Avanza byte a byte (`i += 1`) y realiza `upper[i..]` sobre `&str`.
  - **Impacto / Reproducción:** Identificadores o roles no-ASCII sin comillas en `SHOW GRANTS` provocan panic en el hilo de comandos Rust.

- [x] **#33 — `save_routine` y `save_trigger` borran el objeto original antes de crear el nuevo sin respaldo ni rollback**  
  - **Resuelto:** `save_routine`/`save_trigger` guardan la definición original antes del `DROP` y, si el nuevo DDL falla, la recrean (`replace_with_rollback`); el error indica si se restauró o incluye la definición original. Test en SQLite.
  - **Ubicación:** `src-tauri/src/db/routine.rs:209-237` (`save_routine`), `src-tauri/src/db/trigger.rs:43-64` (`save_trigger`)
  - **Causa raíz:** Ejecutan `DROP ... IF EXISTS` antes del nuevo DDL (auto-commit en MySQL y sin transacción en SQLite).
  - **Impacto / Reproducción:** Guardar una edición con error de sintaxis destruye permanentemente la rutina o trigger original.

- [x] **#34 — Bypass de Privacy Mode en IA por coincidencia de subcadena ingenua**  
  - **Resuelto:** `is_local_endpoint` parsea la URL y solo evalúa el host (loopback, rangos privados IPv4, `::1`, `fc00::/7`, `localhost` exacto); tests con URLs remotas que antes pasaban.
  - **Ubicación:** `src-tauri/src/db/ai/mod.rs:25-33,54-61` (`is_local_endpoint`, `create_ai_provider`)
  - **Causa raíz:** Comprueba `.contains("10.")`, `.contains("localhost")`, etc. sobre toda la URL en vez de parsear el host.
  - **Impacto / Reproducción:** URLs remotas como `https://api.provider.com/v10.0/...` o `https://localhost.example.com/...` eluden el bloqueo de Privacy Mode.

- [x] **#35 — Updater portable falla en abierto (fail-open) al verificar SHA-256**  
  - **Resuelto:** El `.sha256` es obligatorio (fail-closed): si no se obtiene o no es válido se cancela la actualización (`require_sha256`). El workflow de release ya lo publica.
  - **Ubicación:** `src-tauri/src/updater.rs:174-182,265-271` (`install_portable_update`)
  - **Causa raíz:** Si falla la petición `.sha256` devuelve `None` y omite la validación criptográfica.
  - **Impacto / Reproducción:** Ante un fallo transitorio o manipulación de la petición `.sha256`, reemplaza y ejecuta `PyroStudio.exe` sin verificar hash.

- [x] **#36 — `check_sql_safety` hardcodea reglas de MySQL ignorando el motor de la sesión activa**  
  - **Resuelto:** `check_sql_safety` usa el motor de la sesión activa (`service::check_sql_safety`); sin sesión aplica reglas MySQL.
  - **Ubicación:** `src-tauri/src/db/mod.rs:558-561` (`check_sql_safety`)
  - **Causa raíz:** Llama a `safe_mode::analyze_sql_safety(&sql)` (`DbEngine::MySql`) sin consultar el motor activo en `DbState`.
  - **Impacto / Reproducción:** En SQLite, sentencias como `SELECT '\'; DROP TABLE users;'` se reportan seguras en UI y luego fallan en `execute_query` con `SafeModeConfirmationRequired`.

- [x] **#37 — `TunnelBackend::execute_script` ignora `stop_on_error: false`**  
  - **Resuelto:** Nuevo campo `continueOnError` en ambos túneles PHP (retrocompatible) y `parse_query_outcomes` registra cada error y sigue leyendo; `TunnelBackend::execute_script` reenvía `stop_on_error`. Probado contra el PHP real.
  - **Ubicación:** `src-tauri/src/db/backend.rs:485-498`, `tunnel/pyro_tunnel.php:1494`, `tunnel/pyro_tunnel_sqlite.php:785`
  - **Causa raíz:** `_stop_on_error` no se reenvía y ambos scripts PHP ejecutan `break` incondicionalmente ante `$errno > 0`.
  - **Impacto / Reproducción:** Los scripts con `stop_on_error = false` sobre túnel HTTP abortan en el primer error.

- [x] **#38 — `manual_tx::next_status` falla con `ROLLBACK TO SAVEPOINT` y comentarios iniciales**  
  - **Resuelto:** `next_status` tokeniza (ignora comentarios), evalúa cada sentencia y trata `ROLLBACK [WORK] TO [SAVEPOINT]` como parcial.
  - **Ubicación:** `src-tauri/src/db/manual_tx.rs:229-243` (`next_status`)
  - **Causa raíz:** Solo compara `sql.split_whitespace().next()` con `"COMMIT" | "ROLLBACK"`.
  - **Impacto / Reproducción:** `ROLLBACK TO SAVEPOINT sp1` reinicia `pending_statements` a `0` con la transacción abierta; `/* c */ COMMIT;` no lo reinicia.

- [x] **#39 — Schema Diff omite columnas anteriores de Foreign Keys compuestas**  
  - **Resuelto:** Schema Diff fusiona las filas de cada FK compuesta antes de comparar e informa el cambio de columnas.
  - **Ubicación:** `src-tauri/src/db/diff.rs:233-248` (`compare_foreign_keys`)
  - **Causa raíz:** Indexa el `HashMap` solo por `f.name`, sobrescribiendo las columnas previas de FKs compuestas.
  - **Impacto / Reproducción:** Cambios en columnas no finales de una FK compuesta pasan desapercibidos en Schema Diff.

- [x] **#40 — Importación por lotes en SQLite excede `SQLITE_MAX_VARIABLE_NUMBER` (32,766) en tablas anchas**  
  - **Resuelto:** Límite de parámetros por motor (`max_bound_parameters`: 60.000 MySQL, 32.000 SQLite).
  - **Ubicación:** `src-tauri/src/excel/importer.rs:900-902` (`import_batched`)
  - **Causa raíz:** Calcula `60_000 / mapped_columns.len()` (límite MySQL) sin considerar el límite de 32,766 de SQLite.
  - **Impacto / Reproducción:** Importaciones en tablas SQLite de >65 columnas con lote 500 fallan con `too many SQL variables`.

- [x] **#41 — Importación `Update`/`Delete` y `cleanup_created_table` en SQLite hardcodean backticks de MySQL y fallan con `database` vacío**  
  - **Resuelto:** `build_update_query`/`build_delete_query`/`push_key_conditions` reciben el dialecto y `cleanup_created_table` usa `dialect.qualify_table` con base opcional; test con comillas SQLite.
  - **Ubicación:** `src-tauri/src/excel/importer.rs:1027-1035,1453,1489` (`cleanup_created_table`, `build_update_query`, `push_key_conditions`)
  - **Causa raíz:** Usa `quote_identifier` (MySQL) en lugar de `dialect.quote_identifier` y exige `req.database` no vacío en `cleanup_created_table`.
  - **Impacto / Reproducción:** No limpia la tabla temporal creada si falla un import estricto en SQLite con `database` vacío y rompe columnas con comillas/backticks.

- [x] **#42 — Paginación keyset con PK compuesta invierte el orden cuando la primera columna omite `ASC` explícito**  
  - **Resuelto:** `is_keyset_eligible` trata los términos sin dirección como `ASC` (u `order_dir` si hay un solo término, igual que `order_clause`); tests añadidos.
  - **Ubicación:** `src-tauri/src/db/table.rs:448-460,622-652` (`fetch_table_chunk`, `is_keyset_eligible`)
  - **Causa raíz:** `is_keyset_eligible` ignora términos sin dirección explícita (que en SQL significan `ASC`) y toma `DESC` de una columna posterior para toda la PK.
  - **Impacto / Reproducción:** `ORDER BY col1, col2 DESC` se reescribe como `ORDER BY col1 DESC, col2 DESC`.

- [x] **#43 — Backup estructurado filtra la sesión snapshot y deja `manifest.json` en `InProgress` al fallar**  
  - **Resuelto:** `execute_backup` abre/libera la sesión snapshot en un envoltorio y, ante cualquier error, marca `manifest.json` como `Failed` con el error (`mark_manifest_failed`); tests añadidos.
  - **Ubicación:** `src-tauri/src/db/backup/engine.rs:317-937` (`execute_backup`)
  - **Causa raíz:** Más de 15 retornos tempranos `?` entre la apertura de `snapshot_session` y su cierre, sin marcar `BackupStatus::Failed` en error.
  - **Impacto / Reproducción:** Deja transacciones snapshot abiertas e impide que `retention.rs` limpie directorios de backups fallidos.

- [x] **#44 — Directory Restore silencia errores de vistas, rutinas y triggers**  
  - **Resuelto:** `restore_object_file` cuenta éxitos/fallos de vistas, rutinas y triggers, los reporta en `errors` y respeta `stop_on_error` (reactivando las FK); test en SQLite.
  - **Ubicación:** `src-tauri/src/db/backup/restore.rs:203,219,370` (`execute_directory_restore`)
  - **Causa raíz:** `let _ = backend.execute_query(...)` descarta errores ignorando `stop_on_error` y el conteo de fallos.
  - **Impacto / Reproducción:** Errores al restaurar vistas, rutinas o triggers nunca aparecen en `DirectoryRestoreSummary`.

- [x] **#45 — Desajuste de ordenamiento en paginación de PK tipo `BIT` en SQL Dump y Backup**  
  - **Resuelto:** `build_chunk_query_with_select_dialect` califica las columnas de la clave con la tabla en `WHERE`/`ORDER BY`, así nunca resuelven al alias `HEX(col) AS col`. Verificado en MariaDB (`10,3,9` → `3,9,10`).
  - **Ubicación:** `src-tauri/src/db/sql_dump.rs:23,248,861-867`, `src-tauri/src/db/backup/engine.rs:648-664,736-745`
  - **Causa raíz:** `ORDER BY` ordena lexicográficamente por el alias `HEX(id)` mientras `WHERE` compara numéricamente `0x...`.
  - **Impacto / Reproducción:** Tablas con PK `BIT` > 2,000 filas pueden omitir filas o entrar en bucle al exportar/respaldar.

### Frontend
- [x] **#46 — `executeQueryInternal` cancela el timer de timeout de una consulta más reciente**  
  - **Resuelto:** El `finally` de `executeQueryInternal` solo limpia el timer de timeout si la ejecución sigue siendo la actual (`executionEpochRef`).
  - **Ubicación:** `src/components/QueryEditorTab.tsx:570-580` (`executeQueryInternal`)
  - **Causa raíz:** `finally` limpia `timeoutTimerRef.current` fuera de la guarda `executionEpochRef.current === currentEpoch`.
  - **Impacto / Reproducción:** Al lanzar una consulta #2 mientras #1 sigue en curso, cuando #1 termina desactiva el timeout de #2.

- [x] **#47 — Ordenamiento de `VisualFilterBuilder` se pierde al paginar/hacer scroll infinito y se ignora en Modo Consulta**  
  - **Resuelto:** En Modo Tabla el ORDER BY del constructor pasa a ser el orden del grid (`sortColumn`), así páginas y scroll infinito lo conservan; en Modo Consulta se aplica en memoria con `sortRowsByRules`. Restablecer el filtro quita solo el orden que vino del constructor.
  - **Ubicación:** `src/components/DataGridCanvas.tsx:379,577,696-712`
  - **Causa raíz:** `onApply` pasa `sortSql` solo a la carga inicial sin sincronizar `sortColumn`/`sortDirection`, y en Modo Consulta ignora `sortSql`/`sortRules`.
  - **Impacto / Reproducción:** La página 2 o el siguiente bloque de scroll infinito revierten el orden visual en Modo Tabla; en Modo Consulta no ordena nada.

- [x] **#48 — `handleApplyStagedChanges` llama `generateSqlForTable` fuera de `try/catch` y `GridModals` lo llama en cada render**  
  - **Resuelto:** `generateSqlForTable` se ejecuta dentro del `try` de `handleApplyStagedChanges`, y `GridModals` solo genera el SQL con el modal abierto (`safeGenerateSql` muestra el error como comentario).
  - **Ubicación:** `src/components/dataGrid/useRecordActions.ts:285-310`, `src/components/dataGrid/GridModals.tsx:70-78`
  - **Causa raíz:** Un error en `generateSqlForTable` antes del `try` deja `isApplyingStaged` en `true` para siempre; en `GridModals` se ejecuta en cada render aunque el modal de vista previa esté cerrado.
  - **Impacto / Reproducción:** Puede bloquear el botón Aplicar o provocar un crash de renderizado en todo el grid.

- [x] **#49 — `GridCellContextMenu` muestra el nombre de columna equivocado tras reordenar y copia `"[object Object]"` en JSON**  
  - **Resuelto:** El encabezado usa `effectiveColumnNames[col]` y la copia serializa objetos con `JSON.stringify` (`cellCopyText`).
  - **Ubicación:** `src/components/dataGrid/GridCellContextMenu.tsx:103,242-245`
  - **Causa raíz:** Lee `dataResult?.columns[col]` en vez de `effectiveColumnNames[col]` y usa `String(cellVal)` para celdas objeto.
  - **Impacto / Reproducción:** Menú contextual con nombre de columna incorrecto tras arrastrar columnas y copia corrupta en columnas JSON.

- [x] **#50 — `handleSelectColumn` crea selecciones fuera de rango cuando hay filtro/búsqueda cliente activa**  
  - **Resuelto:** `handleSelectColumn` usa el número de filas mostradas (`getDisplayRowCount`) en lugar de las cargadas.
  - **Ubicación:** `src/components/dataGrid/useHeaderActions.ts:84-109`
  - **Causa raíz:** Usa `dataResult?.rows?.length` en lugar de `displayRows.length` para la altura de la selección.
  - **Impacto / Reproducción:** «Seleccionar columna» con filtro cliente activo crea un rango mayor a las filas renderizadas.

- [x] **#51 — Extractor SQL frontend rompe bloques `BEGIN ... END` / `DELIMITER` y emite sentencias de solo comentarios**  
  - **Resuelto:** El extractor reconoce `DELIMITER`, mantiene juntos los cuerpos `BEGIN … END` de procedimientos/funciones/triggers/eventos, descarta segmentos de solo comentarios y, en modo sentencia, envía esas sentencias envueltas en un `DELIMITER` temporal (verificado contra el splitter de Rust).
  - **Ubicación:** `src/services/sqlStatementExtractor.ts:28-162` (`extractSqlStatements`)
  - **Causa raíz:** Divide incondicionalmente por `;` sin respetar `DELIMITER` ni `BEGIN ... END`, y solo valida `rawText.length > 0` sin descartar bloques de solo comentarios.
  - **Impacto / Reproducción:** Ejecutar un trigger/procedimiento en el cursor lo trunca en el primer `;` interno; un comentario final se envía como consulta ejecutable.

- [x] **#52 — Cachés de módulo obsoletos al cambiar de workspace (`snippetsStorage`, `maskingProfiles`)**  
  - **Resuelto:** Las cachés de snippets y los hashes de perfiles de enmascaramiento quedan asociados a la identidad del workspace (`workspaceIdentity`) y se descartan al cambiar.
  - **Ubicación:** `src/services/snippetsStorage.ts:65,98-140`, `src/services/maskingProfiles.ts:20,68-85`, `src/stores/workspaceStore.ts:102-165`
  - **Causa raíz:** Cachés y mapas `hashes` a nivel de módulo nunca se invalidan al cambiar de workspace o pasar a modo local.
  - **Impacto / Reproducción:** Provoca falsos conflictos `WS_CONFLICT` o sobrescribe datos del nuevo workspace con los del anterior.

- [x] **#53 — Duplicar una conexión de túnel HTTP en modo local comparte los mismos IDs de credenciales en el Vault**  
  - **Resuelto:** `duplicateConnection` comparte con la versión async `duplicateProfile`, que genera IDs de Vault propios para el túnel y el token.
  - **Ubicación:** `src/services/connectionStorage.ts:240-256` (`duplicateConnection`)
  - **Causa raíz:** A diferencia de `duplicateConnectionAsync`, `duplicateConnection` copia `...source` sin regenerar `tunnel_credential_id` ni `token_credential_id`.
  - **Impacto / Reproducción:** Cambiar la contraseña o token del duplicado sobrescribe los secretos del perfil original en el Vault.

- [x] **#54 — Capacidades del servidor anterior se conservan si falla `getServerCapabilities` al cambiar de conexión**  
  - **Resuelto:** `loadCapabilities(engine)` descarta las capacidades previas al conectar y, si la carga falla en SQLite, `supportsFeature` aplica las funciones de SQLite en lugar de habilitarlo todo.
  - **Ubicación:** `src/stores/capabilitiesStore.ts:30-41` (`loadCapabilities`), `src/stores/connectionStore.ts:58-83` (`connect`)
  - **Causa raíz:** `connect` no limpia las capacidades previas antes de cargar las nuevas y `loadCapabilities` conserva el estado anterior si la llamada falla.
  - **Impacto / Reproducción:** Al pasar de MariaDB a SQLite (o servidor restringido) con fallo de consulta de capacidades, siguen habilitadas funciones exclusivas de MariaDB.

- [x] **#55 — `MYSQL_DDL.createTable` emite `undefined` literal y hardcodea `CHARSET=utf8mb4`**  
  - **Resuelto:** `tableOptions` omite `ENGINE`/`COLLATE` ausentes, deriva el charset de la colación y rechaza valores que no sean identificadores.
  - **Ubicación:** `src/services/ddl/mysqlDdl.ts:94` (`createTable`)
  - **Causa raíz:** Interpola `spec.engine` y `spec.collation` opcionales sin valores por defecto y fuerza `utf8mb4` aunque la colación sea de otro charset.
  - **Impacto / Reproducción:** Genera SQL inválido (`ENGINE=undefined` / Error 1253).

- [x] **#56 — `sqliteDefault` deja pasar comillas sin escapar y literales `Infinity`/`0x10` como SQL crudo**  
  - **Resuelto:** `sqliteDefault` (TS) y `default_expression` (Rust) aceptan solo literales numéricos de SQLite y cadenas con comillas internas dobladas; el resto se entrecomilla.
  - **Ubicación:** `src/services/ddl/sqliteDdl.ts:23-32` (`sqliteDefault`)
  - **Causa raíz:** Valida solo inicio/fin con `'` sin verificar comillas internas dobladas y acepta cualquier `!Number.isNaN(Number(raw))`.
  - **Impacto / Reproducción:** Valores por defecto como `'it's'` o `Infinity` producen DDL inválido en SQLite.

- [x] **#57 — Modal Backup/Restore se puede cerrar en medio de una operación y ejecuta Restore destructivo sin confirmación**  
  - **Resuelto:** El modal no se cierra (X, Escape ni clic fuera) mientras `isBusy`, y restaurar sobre una base existente pide confirmación (textos es/en).
  - **Ubicación:** `src/components/BackupRestoreModal.tsx:37-45`, `src/components/backupRestore/useBackupRestoreState.ts:250-259`, `src/components/backupRestore/BackupRestoreFooter.tsx:178`
  - **Causa raíz:** `<Modal>` permite Escape, clic fuera y botón `X` sin comprobar `isBusy`; el botón Restore invoca `handleStartRestore` sin confirmación.
  - **Impacto / Reproducción:** Cerrar desmonta listeners mientras el backend sigue ejecutando, y un clic en Restore sobrescribe la BD sin pedir confirmación.

- [x] **#58 — Importación Excel fuerza silenciosamente la columna 0 como clave en tablas sin PK y permite cerrar durante la ejecución**  
  - **Resuelto:** Sin PK real no se envía ninguna clave oculta: las claves vienen solo de la asignación (`is_key`); la columna Excel de la PK es la asignada a ella. La X se desactiva durante la ejecución.
  - **Ubicación:** `src/components/excelImport/useImportWizard.ts:175-191,234-236,299`, `src/components/ExcelImportModal.tsx:78-86,135`
  - **Causa raíz:** `primaryKeyDb` y `primaryKeyExcel` se inicializan a la columna 0 sin exponerse en `StepMode`, y se mezclan en `key_columns` en el backend; el botón `X` sigue activo durante `isExecuting`.
  - **Impacto / Reproducción:** En tablas sin PK en modos `Update`/`AppendUpdate`/`Delete`, siempre incluye la columna 0 aunque el usuario elija otra clave; cerrar durante la ejecución reinicia el wizard mientras el backend sigue mutando la BD.

- [x] **#59 — Zoom con rueda del ratón en `SchemaDesignerTab` nunca se adjunta tras cargar el esquema**  
  - **Resuelto:** El listener de la rueda se adjunta mediante un callback ref cuando el viewport existe (tras el spinner).
  - **Ubicación:** `src/components/SchemaDesignerTab.tsx:388-404,824-830`
  - **Causa raíz:** El `useEffect` del evento `wheel` tiene dependencias `[]` mientras `viewportRef` está desmontado por el `<Spinner />` inicial.
  - **Impacto / Reproducción:** La rueda del ratón no hace zoom en el diseñador de esquemas.

- [x] **#60 — `ErDiagramTab.openTable` usa un ID de pestaña no estándar (`tab_table_...`), generando pestañas duplicadas y huérfanas**  
  - **Resuelto:** `ErDiagramTab.openTable` usa el ID estándar `table-<db>-<tabla>`.
  - **Ubicación:** `src/components/ErDiagramTab.tsx:172-180`, vs `src/App.tsx:579,631,1234`
  - **Causa raíz:** Usa `tab_table_${database}_${table}` en lugar de `table-${dbName}-${tableName}`.
  - **Impacto / Reproducción:** Abrir una tabla desde el diagrama ER duplica la pestaña si ya estaba abierta y no se cierra al eliminar o renombrar la tabla.

- [x] **#61 — Promesas rechazadas sin capturar al eliminar secuencias/eventos o alternar eventos en `Sidebar`**  
  - **Resuelto:** Alternar, eliminar secuencias y eliminar eventos capturan errores, los reportan (textos es/en) y cierran el menú/diálogo.
  - **Ubicación:** `src/components/Sidebar.tsx:1370-1375,1451-1456,1468-1473`, `src/stores/schemaStore.ts:181-197`
  - **Causa raíz:** Llama a `toggleEvent`, `dropSequence` y `dropEvent` sin `try/catch`.
  - **Impacto / Reproducción:** Errores de permisos dejan promesas rechazadas sin aviso al usuario y el menú contextual de evento abierto.

- [x] **#62 — Race condition con `abortedRef` compartido en `useDatabaseAgent`**  
  - **Resuelto:** `useDatabaseAgent` usa un identificador por ejecución (`runIdRef`); una petición detenida o reemplazada no escribe en el chat ni toca los timers ni `isRunning` de la siguiente. Test que falla con el código anterior.
  - **Ubicación:** `src/components/agent/useDatabaseAgent.ts:61,123,131-185,203-210` (`send`, `stop`)
  - **Causa raíz:** Un único booleano `abortedRef` se reinicia a `false` al lanzar un nuevo prompt mientras la petición anterior sigue en vuelo.
  - **Impacto / Reproducción:** Detener un prompt A y enviar B inmediatamente hace que A contamine el chat, cancele los timers de B y marque `isRunning(false)` prematuramente.

---

## Bajos (6)

- [x] **#63 — Valores MySQL `TIME` negativos o `>= 24:00:00` se decodifican como `NULL` en el grid interactivo**  
  - **Resuelto:** `TIME` se decodifica con `MySqlTime` y se formatea como MySQL (`format_mysql_time`: `-05:00:00`, `48:30:00`, `12:34:56.5`); la exportación usa el mismo formato. Verificado en MariaDB. Nota: `MySqlTime::is_negative()` de sqlx 0.8 está invertido, se usa `sign().is_negative()`.
  - **Ubicación:** `src-tauri/src/db/mysql/row.rs:128-132` (`cell_to_json_typed`), vs `src-tauri/src/db/mysql/export.rs:67`
  - **Causa raíz:** Decodifica con `chrono::NaiveTime` (solo `00:00:00..23:59:59`) en lugar de `sqlx::mysql::types::MySqlTime`.
  - **Impacto / Reproducción:** Duraciones `TIME` como `'-05:00:00'` o `'48:30:00'` se muestran como `NULL` en el grid.

- [x] **#64 — Estado modificado de `QueryEditorTab` sobrescribe el estado limpio de `useSavedQueryLink` tras guardar**  
  - **Resuelto:** El efecto de `QueryEditorTab` ya no marca la pestaña cuando está vinculada a una consulta guardada; ese estado lo gestiona solo `useSavedQueryLink` contra el último SQL guardado.
  - **Ubicación:** `src/components/QueryEditorTab.tsx:889-894`, `src/components/queryEditor/useSavedQueryLink.ts:40-42`
  - **Causa raíz:** Un segundo `useEffect` compara siempre `query !== initialQuery` en lugar de `savedSql`.
  - **Impacto / Reproducción:** Tras guardar una consulta editada, escribir y deshacer un carácter vuelve a marcar la pestaña como modificada aunque coincida con lo guardado.

- [x] **#65 — Eliminar todas las conexiones en modo local resucita los presets por defecto**  
  - **Resuelto:** `getSavedConnections` respeta una lista vacía guardada; los presets solo se siembran si nunca se guardó nada.
  - **Ubicación:** `src/services/connectionStorage.ts:126-166` (`getSavedConnections`)
  - **Causa raíz:** Exige `parsed.length > 0` para devolver lo guardado; cuando es `[]`, vuelve a `DEFAULT_PRESETS`.
  - **Impacto / Reproducción:** Al borrar la última conexión local, en la siguiente lectura reaparecen `MariaDB Local (3306)` y `Docker MariaDB (3307)`.

- [x] **#66 — Parámetros IPC ignorados silenciosamente en `tauriDb.ts`**  
  - **Resuelto:** `pick_backup_directory_dialog` acepta y usa `default_path`; `maxPreviewRows` y `connectionId` (sin llamadores) se eliminaron de las firmas TS.
  - **Ubicación:** `src/services/tauriDb.ts:548-560` (`previewExcelFile` → `maxPreviewRows`), `src/services/tauriDb.ts:794-803` (`executeDirectoryBackup` → `connectionId`), `src/services/tauriDb.ts:866-871` (`pickBackupDirectoryDialog` → `defaultPath`)
  - **Causa raíz:** Los comandos Rust correspondientes (`src-tauri/src/excel/mod.rs:76-79`, `src-tauri/src/db/mod.rs:799-802,928`) no aceptan esos parámetros.
  - **Impacto / Reproducción:** Los argumentos pasados por los llamadores se descartan en la frontera IPC.

- [x] **#67 — `exportToPhpArray` y `exportToTsArray` producen `"[object Object]"` para JSON y no escapan comillas en claves PHP**  
  - **Resuelto:** `exportToPhpArray`/`exportToTsArray` serializan celdas JSON y escapan las claves PHP (`phpString`).
  - **Ubicación:** `src/utils/formatCopy.ts:118-150` (`exportToPhpArray`, `exportToTsArray`)
  - **Causa raíz:** Coerciona objetos no nulos con `String(val)` en lugar de `JSON.stringify(val)` e interpola `'${col}'` en PHP sin escapar `'` ni `\`.
  - **Impacto / Reproducción:** Copiar filas con JSON como array PHP/TS pierde datos y nombres de columna con comilla simple rompen la sintaxis PHP.

- [x] **#68 — Columna `table_name` sin escapar comillas en `exportIndexAdvisorCsv`**  
  - **Resuelto:** `buildIndexAdvisorCsv` entrecomilla todas las columnas de texto igual, incluida `table_name`.
  - **Ubicación:** `src/services/diagnosticExport.ts:117` (`exportIndexAdvisorCsv`)
  - **Causa raíz:** Interpola `"${rec.table_name}"` sin `.replace(/"/g, '""')`, a diferencia del resto de columnas en las líneas 118–122.
  - **Impacto / Reproducción:** Nombres de tabla con comillas dobles rompen el formato CSV exportado.
