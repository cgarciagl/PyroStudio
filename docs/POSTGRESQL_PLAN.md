# Plan: soporte de PostgreSQL en PyroStudio

> **Documento histórico de planificación.** El soporte de PostgreSQL descrito en este plan (fases 0 a 7, incluyendo túnel `pyro_tunnel_pgsql.php`, `EXPLAIN ANALYZE` con rollback, gestión de esquemas, editor de enums y demo Docker en `docs/demo/postgres/`) **ya está implementado en `main`**. Las secciones y diagramas siguientes conservan la redacción original de diseño como referencia; cada fase incluye su nota «Hecho» con lo construido. Los respaldos programados (perfiles con copias `.sql` y retención, `backup/sql_file.rs`) se agregaron el 2026-12-22. Pendientes para después de 2.0: particiones y respaldos por directorio o binlog.

*Plan de análisis original (diciembre 2026), basado en el código de `main` al commit `af578e5`.*

## 1. Resumen

> **Versión objetivo: PyroStudio 2.0.** El soporte de PostgreSQL, incluido el túnel `pyro_tunnel_pgsql.php`, se publicará en la versión 2.0. Mientras tanto se desarrolla en `main` detrás del motor nuevo, sin cambiar nada para MariaDB/MySQL ni SQLite.

La integración de SQLite dejó una base muy buena: PostgreSQL entra como un **tercer valor de `DbEngine`** que implementa los mismos contratos (`DatabaseBackend`, `Dialect`, `SchemaIntrospector`, `EngineFeature`), y el frontend ya oculta lo que el motor no declara. No hace falta rediseñar la arquitectura.

Lo caro no es la conexión, sino los módulos que hoy hablan "MariaDB puro" (`information_schema` con columnas de MySQL, `SHOW ...`, `KILL`, binlog) y que habrá que ir habilitando uno por uno detrás de `EngineFeature`.

**Esfuerzo total estimado:** unas **12 a 14 semanas** de trabajo de una persona para llegar a paridad razonable; una **primera versión útil (fases 0 a 3) en 6 a 8 semanas**.

## 2. Cómo está abstraída hoy la capa de motores

```mermaid
flowchart TB
    UI[Frontend React<br/>capabilitiesStore · sqlDialect.ts · ddl/*]
    UI -->|invoke| CMD[Comandos Tauri / service.rs]
    CMD --> ENG{{DbEngine<br/>MySql · Sqlite · <b>Postgres</b>}}
    ENG --> DIA[Dialect<br/>comillas, literales, upsert, índices]
    ENG --> INT[SchemaIntrospector<br/>tablas, columnas, PK, FK, índices, triggers]
    ENG --> FEAT[EngineFeature<br/>qué pantallas se muestran]
    CMD --> BK[DatabaseBackend<br/>query, script, tx, stream, cancelar]
    BK --> D1[mysql/ DirectBackend<br/>sqlx MySqlPool]
    BK --> D2[sqlite/ backend<br/>sqlx SqlitePool]
    BK --> D3[<b>postgres/ backend</b><br/>sqlx PgPool]
    BK --> TUN[tunnel.rs<br/>HTTP → PHP]
    TUN --> P1[pyro_tunnel.php · mysqli]
    TUN --> P2[pyro_tunnel_sqlite.php]
    TUN --> P3[<b>pyro_tunnel_pgsql.php · pdo_pgsql</b>]
    style D3 fill:#fde2c8,stroke:#e8590c
    style P3 fill:#fde2c8,stroke:#e8590c
```

Lo que ya existe y PostgreSQL reutiliza tal cual:

| Pieza | Archivo | Estado para PG |
|---|---|---|
| Enum de motor | `db/engine.rs` | Agregar `Postgres` |
| Contrato de ejecución | `db/backend.rs` (`DatabaseBackend`) | Implementar `postgres/backend.rs` |
| Dialecto | `db/dialect.rs` | Agregar `PostgresDialect` (muy parecido a `SqliteDialect`: comillas dobles, `ON CONFLICT`) |
| Introspección | `db/introspect.rs` | Agregar `postgres/introspector.rs` sobre `pg_catalog` |
| Funciones por motor | `db/features.rs` | Lista nueva para PG |
| sqlx | `Cargo.toml` | Activar la feature `postgres` (+ `uuid`, `ipnetwork`) |
| SSH | `db/ssh.rs` | Funciona igual (es TCP) |
| Editor | `src/services/sqlDialect.ts` | `@codemirror/lang-sql` ya trae `PostgreSQL` |
| DDL frontend | `src/services/ddl/` | Agregar `postgresDdl.ts` junto a `mysqlDdl.ts` y `sqliteDdl.ts` |

Puntos con más código específico de motor (referencias a `DbEngine` en Rust): `schema_design.rs` (50), `transfer.rs` (39), `tunnel.rs` (22), `restore.rs` (19). En el frontend hay unas 34 comparaciones con `'sqlite'` repartidas en ~33 archivos.

## 3. La decisión clave: base de datos vs. esquema

PostgreSQL tiene un nivel más que MariaDB, y además **una conexión solo ve una base de datos** (no existe `USE otra_bd`).

```
MariaDB:     Servidor ─► Base de datos ─────────────► Tablas
PostgreSQL:  Servidor ─► Base de datos ─► Esquema ─► Tablas
                         (1 conexión = 1 BD)
```

**Recomendación: mapear el nivel "base de datos" de PyroStudio a los *esquemas* de PostgreSQL**, y elegir la base de datos de PG en la conexión (igual que SQLite elige un archivo y muestra `main` + adjuntas).

```mermaid
flowchart LR
    subgraph Conexión PG
      direction TB
      C["Perfil: host, puerto 5432,<br/>usuario, <b>base de datos = ventas</b>"]
    end
    C --> S1["public  (nivel 'database' de Pyro)"]
    C --> S2["contabilidad"]
    C --> S3["auditoria"]
    S1 --> T1[clientes]
    S1 --> T2[pedidos]
    S2 --> T3[polizas]
```

- Ventajas: el árbol, las pestañas, los favoritos, los workspaces y todos los parámetros `database: Option<&str>` funcionan sin cambios; `database` se traduce a `SET search_path` por conexión del pool (equivalente al `USE` actual en `acquire_scoped`).
- Desventaja: para ver otra BD del mismo servidor hay que abrir otro perfil. Se mitiga con un selector "Cambiar base de datos" que reabre el pool (fase 2) y, si se pide, un nivel extra opcional más adelante.
- Alternativa descartada por ahora: un nivel nuevo en el árbol. Toca store, tabs, favoritos, workspaces (`.pyrows`), ER y transferencias; es el cambio más invasivo del plan y no aporta lo suficiente para la v1.

Esquemas de sistema (`pg_catalog`, `information_schema`, `pg_toast`) ocultos por defecto.

## 4. Fases

```mermaid
gantt
    dateFormat  X
    axisFormat  sem %s
    section Base
    F0 Spike y decisiones          :f0, 0, 1
    F1 Conexión y consultas        :f1, after f0, 2
    section v1 útil
    F2 Explorador y grid           :f2, after f1, 2
    F3 Edición y diseño de tablas  :f3, after f2, 2
    section Paridad
    F4 Backup / restore / transfer :f4, after f3, 2
    F5 Herramientas de servidor    :f5, after f3, 2
    F6 Túnel PHP pdo_pgsql         :f6, after f4, 1
    F7 IA, ER, pulido, release     :f7, after f6, 2
```

### Fase 0. Spike y decisiones (≈1 semana) · riesgo bajo
- Confirmar el mapeo BD/esquema de la sección 3.
- Decidir versión de sqlx: el repo usa **0.8** y ya salió **0.9.1** (nov 2026). Conviene subir primero en un cambio aparte, o fijar PG en 0.8 y migrar después.
- Probar cómo leer **cualquier tipo de PG como texto** para el grid. Con el protocolo simple (`raw_sql`) PG devuelve todo en formato texto, lo que evitaría mapear cada OID; hay que validarlo con arrays, `jsonb`, `numeric`, `interval`, `bytea` y tipos de extensiones (PostGIS).
- Agregar un servicio `postgres:16` y `postgres:17` en `ci.yml` para pruebas de integración (hoy CI no levanta ninguna BD).

### Fase 1. Conexión y editor de consultas (≈2 semanas) · riesgo medio
- `DbEngine::Postgres`, `PostgresDialect`, `postgres/{connect,backend,row}.rs` con `PgPool`, TLS (`sslmode`), SSH.
- `ConnectionModal` / `useConnectionForm.ts`: motor PostgreSQL, puerto 5432, campo "base de datos" obligatorio, modo SSL.
- Ejecución, scripts, streaming, transacciones (`supports_transactions = true`), cancelación con `pg_cancel_backend(pid)` en lugar de `KILL QUERY`.
- `capabilities.rs`: variante `PostgreSql`, parseo de `version()`.
- Editor: dialecto `PostgreSQL` de CodeMirror, formateador `postgresql`, consulta inicial.
- **Separador de sentencias**: `sqlStatementExtractor.ts` y `restore.rs` deben entender `$$ ... $$` / `$tag$ ... $tag$` (cuerpos de funciones), `E'...'`, comillas dobles como identificadores y comentarios `/* */` anidados. Es la pieza más propensa a bugs sutiles.
- `safe_mode.rs` y `read_only.rs`: reconocer `RETURNING`, `COPY`, `DO`, `VACUUM`, `CALL`; en solo lectura usar `SET default_transaction_read_only = on` como red extra.

### Fase 2. Explorador, grid y tipos (≈2 semanas) · riesgo medio-alto
- `postgres/introspector.rs` sobre `pg_catalog`: esquemas, tablas, vistas, vistas materializadas, columnas, PK, FK, índices, triggers, autocompletado.
- `table_storage`: PG **no tiene `SHOW CREATE TABLE`**. Hay que reconstruir el DDL con `pg_get_constraintdef`, `pg_get_indexdef`, `pg_get_triggerdef`, `format_type` y la info de identidad/defaults. Es trabajo fino y se reutiliza en backup.
- Grid (`DataGridCanvas.tsx`, `CellInspectorDrawer`): tipos propios de PG.

| Tipo PG | Muestra | Edición |
|---|---|---|
| `uuid` | texto | texto validado |
| `jsonb` / `json` | JSON | inspector JSON existente |
| arrays (`int[]`, `text[]`) | `{1,2,3}` | editor de texto con validación (lista visual después) |
| `enum` propio | texto | combo con `pg_enum` |
| `timestamptz`, `interval` | texto | texto |
| `bytea` | hex | igual que BLOB |
| `numeric` | sin perder precisión | texto |
| `inet`, `cidr`, `macaddr` | texto | texto |
| PostGIS, `tsvector`, otros | texto, solo lectura al inicio | — |

- Filas sin PK: PG no tiene `rowid` estable (`ctid` cambia con `UPDATE`/`VACUUM`). ~~Esas tablas quedan de solo lectura.~~ **Hecho distinto:** se editan con el modo "usar todas las columnas" de siempre; la sentencia se acota a un solo `ctid` (`... AND ctid = (SELECT ctid ... LIMIT 1)`), que equivale al `LIMIT 1` de MariaDB. Las columnas sin operador `=` (`json`, `xml`, geométricas) se comparan como texto.
- ~~Selector "Cambiar base de datos" del servidor.~~ Con los esquemas en el nivel de BD, cambiar de esquema ya funciona; la BD de PG se cambia en el perfil.
- Pendiente para después: combo para enums (`pg_enum`); hoy se editan como texto y el servidor valida. Tampoco existe para los `ENUM` de MariaDB.

### Fase 3. Edición de datos y diseño de tablas (≈2 semanas) · riesgo alto
- `update_cell` / `delete_row` / `EditRecordModal` con `RETURNING`.
- `schema_design.rs` (el módulo con más ramas por motor) y `column_change.rs`: `ALTER COLUMN ... TYPE ... USING`, `SET/DROP DEFAULT`, `SET/DROP NOT NULL`, `GENERATED ... AS IDENTITY`, sin `FIRST/AFTER` (`ColumnPosition` no se declara).
- Ventaja de PG: **el DDL es transaccional**, así que "Aplicar cambios" puede ir todo en una transacción y revertirse si algo falla.
- `src/services/ddl/postgresDdl.ts` y presets de columnas (`serial`/identity, `uuid` con `gen_random_uuid()`, `jsonb`, `timestamptz`).
- Comentarios con `COMMENT ON`, índices (`btree`, `gin`, `gist`, `brin`, `CONCURRENTLY`), FK y PK editors.

> **Hecho (fase 3):** el diseñador y el editor de columnas usan el mismo motor (`schema_design.rs`): `ALTER COLUMN` solo para lo que cambió, identity con `setval` para seguir tras el máximo existente, PK por nombre de constraint, `COMMENT ON COLUMN` y la migración completa en una transacción (si un paso falla, no se aplica nada). Índices GIN, GiST, BRIN y HASH en el gestor de índices. Pendiente: `CONCURRENTLY` (no puede ir dentro de una transacción).

**Con las fases 0 a 3 ya se puede publicar una versión "PostgreSQL beta"**: conectar, explorar, consultar, editar datos y diseñar tablas.

### Fase 4. Backup, restore, importación y transferencia (≈2 semanas) · riesgo alto
- Volcado lógico propio en `sql_dump.rs` / `backup/engine.rs` con el DDL de la fase 2, en el orden correcto: tipos y enums → secuencias → tablas → datos → constraints e índices → vistas → funciones → triggers, y al final `setval()` de secuencias e identidades.
- Consistencia: `BEGIN ISOLATION LEVEL REPEATABLE READ, READ ONLY` en `open_snapshot_session` (más simple que en MariaDB).
- Datos con `COPY ... FROM STDIN` o `INSERT` multi-fila (sqlx soporta `COPY` en PG, mucho más rápido).
- Restore: desactivar FKs con `SET session_replication_role = replica` (requiere superusuario) o diferir constraints; decidir comportamiento sin permisos.
- Fuera de alcance v1: el formato binario de `pg_dump` (`-Fc`). Opcional más adelante: si `pg_dump`/`pg_restore` están instalados, ofrecerlos. Los backups incrementales por binlog (`backup/binlog.rs`) **no aplican** a PG (el equivalente es WAL/PITR, que es del servidor, no del cliente).
- `transfer.rs` y `data_compare.rs`: mapeo de tipos MariaDB ↔ PostgreSQL ↔ SQLite. Esto abre una función muy atractiva: **migrar de MariaDB a PostgreSQL** desde PyroStudio.
- Importar/exportar Excel (`excel/importer.rs` tiene ramas por motor).

> **Hecho (fase 4):** volcado SQL propio en `postgres/dump.rs` dentro de una instantánea `REPEATABLE READ`: tipos (enums, dominios), secuencias, funciones (con `check_function_bodies = false`), tablas sin FKs, datos con `INSERT` multi-fila (`OVERRIDING SYSTEM VALUE` para identity `ALWAYS`), `setval`, índices, FKs, comentarios, vistas, vistas materializadas y triggers. Los nombres salen sin esquema, así que el archivo se restaura en cualquier esquema y **sin superusuario**: las FKs se crean después de los datos. Restaurar crea el esquema si no existe. Funciona también el enmascaramiento de datos. La transferencia copia entre esquemas de PG y entre PG, SQLite y MariaDB (valores con el tipo de la columna destino, `bytea` en hex, identity ajustada tras copiar); las rutinas, eventos y triggers no se copian entre motores distintos, y los triggers de PG esperan a la fase 5 (dependen de funciones). Importar Excel crea tablas con tipos de PG, y la comparación de datos usa literales de PG. Fuera por ahora: `COPY` (los `INSERT` bastan con el protocolo simple), respaldos por directorio, binlog y programados (siguen siendo de MariaDB).

### Fase 5. Herramientas de servidor (≈2 semanas, en paralelo con la 4) · riesgo medio

| EngineFeature | En PostgreSQL |
|---|---|
| Dashboard / HealthMonitor | `pg_stat_database`, `pg_stat_bgwriter`, cache hit ratio |
| ProcessList | `pg_stat_activity` + `pg_cancel_backend` / `pg_terminate_backend` |
| LocksInspector | `pg_locks` + `pg_blocking_pids()` |
| SlowQueryAnalyzer | `pg_stat_statements` (si la extensión está instalada) |
| AnalyzeExecution / EXPLAIN | `EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON)`; adaptar `explainTreeParser.ts` y `QueryPlanViewer.tsx` |
| Users | roles, `GRANT`, membresías (modelo distinto al de MariaDB) |
| Routines | funciones y procedimientos (`pg_get_functiondef`), lenguaje plpgsql |
| Sequences | nativo |
| Partitions | particionado declarativo |
| TableMaintenance | `VACUUM`, `ANALYZE`, `REINDEX` |
| DatabaseManagement | `CREATE/DROP DATABASE` (no puede ejecutarse dentro de transacción) |
| No aplican | `Events` (salvo pg_cron), `SystemVersioning`, `StorageEngines`, `ColumnPosition`, binlog |

Cada una se activa en `features.rs` solo cuando esté lista, así no hace falta terminar todas a la vez.

> **Hecho (fase 5):** activos en PG `TableMaintenance` (ANALYZE, VACUUM, VACUUM FULL, REINDEX), `ProcessList` (cancelar consulta o cerrar sesión), `SlowQueryAnalyzer` (`pg_stat_statements` si está instalada, más las consultas en curso; el análisis usa `EXPLAIN (FORMAT JSON)` y avisa de Seq Scan en tablas grandes), `Routines` (funciones y procedimientos con `pg_get_functiondef`, plantillas plpgsql, ejecutar con `SELECT`/`CALL`; los triggers de PG ya se transfieren), `Sequences` (sin las de identity), `Dashboard`, `HealthMonitor`, `LocksInspector` (`pg_blocking_pids`) y `Users` (roles: atributos en el ámbito global, `USAGE`/`CREATE` por esquema, privilegios por tabla, membresías, límite de conexiones y NOLOGIN, aplicados en una transacción). Pendientes: `AnalyzeExecution` (`EXPLAIN ANALYZE` ejecuta la consulta, falta decidir cómo protegerlo), `Partitions` y `DatabaseManagement`.

### Fase 6. Túnel PHP con pdo_pgsql (≈1 semana) · riesgo medio
- Nuevo `tunnel/pyro_tunnel_pgsql.php` con `pdo_pgsql`, misma seguridad que `pyro_tunnel.php` (token, validación de hosts/IPs, anti DNS rebinding) y el mismo formato de respuesta; tipos reportados con `getColumnMeta()` (`native_type`, `pgsql:oid`).
- `tunnel.rs`: decodificar las celdas PG y `tunnel_script.rs` / `SaveTunnelScriptModal` para ofrecer el script.
- Tests en `tunnel/tests/`.
- **Copiar el script idéntico a `cgarciagl/Tunel-For-Python`** y dar soporte allí.
- Riesgo: muchos hostings compartidos traen `pdo_mysql` pero no `pdo_pgsql`; el script debe detectarlo y dar un mensaje claro.

> **Hecho (fase 6):** `tunnel/pyro_tunnel_pgsql.php` usa la extensión **`pgsql`** (no `pdo_pgsql`): `pg_send_query` es el protocolo simple, acepta varias sentencias y no interpreta `?` ni `:nombre` como parámetros (PDO rompería el operador `?` de jsonb), y los valores llegan en el texto de PostgreSQL, igual que en la conexión directa. Cada columna informa su OID y el cliente la decodifica con las mismas reglas que `postgres/row.rs`. `db` es la base (por defecto `postgres`), `schema` fija el `search_path` y `readOnly=1` activa `default_transaction_read_only`. Puerto por defecto 5432; errores de SQL con su SQLSTATE. Las funciones de seguridad son idénticas a las de `pyro_tunnel.php` (lo verifica `tunnel/tests/tunnel_pgsql_test.php`), y una prueba en Rust compara el túnel con la conexión directa. Si falta la extensión, el script responde 203 con un mensaje claro. Los tres scripts quedaron idénticos en `cgarciagl/Tunel-For-Python`, cuyo cliente ya decodificaba los OID de PostgreSQL.

### Fase 7. IA, diagrama ER, pulido y release (≈2 semanas) · riesgo bajo-medio
- `ai/context.rs`, `ai/agent.rs`, `ai/security.rs`, `assistant.rs`: el prompt debe decir el dialecto correcto (PostgreSQL) y las reglas de seguridad deben reconocer sentencias de PG.
- Diagrama ER: funciona con el introspector; agregar FKs entre esquemas.
- `advisor.rs`, `masking.rs`, `test_data.rs`, `diff.rs` (SchemaDiff).
- README, capturas, demo con Docker, notas de versión.

> **Hecho (fase 7, sin release):** el prompt de la IA ya hablaba PostgreSQL; ahora el contexto incluye también el plan EXPLAIN de PG. `ForeignKeyMetadata.referenced_schema` marca las FKs que cruzan esquemas (PG y MySQL): el diagrama ER dibuja esa tabla como nodo externo (`esquema.tabla`, borde punteado) y el enmascaramiento no la confunde con una tabla local. El asesor de índices usa el introspector en PG y propone `DROP INDEX` / `CREATE INDEX`. La comparación de esquemas genera el script con la sintaxis del motor destino (`SchemaDiffResult.engine`): `ALTER COLUMN` por partes, índices aparte, `BEGIN/COMMIT`, y crea al final las FKs de tablas nuevas (antes se omitían, también en MySQL). Datos de prueba: booleanos `TRUE/FALSE`, uuid, jsonb y FKs a otro esquema. Activos en PG: IndexAdvisor, SchemaDiff, DatabaseAgent, DatabaseReports y Users (en la fase 5 quedó por error en la lista de MySQL). README actualizado y borrador en `docs/RELEASE_NOTES_2.0.md`. **Falta, a propósito:** subir la versión, crear el tag y publicar (Carlos lo revisa antes); capturas y demo con Docker. Pendientes técnicos: particiones y crear/borrar bases.

> **Hecho (después de la fase 7):** `AnalyzeExecution` activo en PG: `EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON)` corre siempre entre `BEGIN` y `ROLLBACK` en una sola sesión (si falla, la conexión se cierra y también se revierte), solo para una sentencia SELECT/WITH/TABLE/VALUES/INSERT/UPDATE/DELETE/MERGE. El editor tiene el botón «Ejecutar con ANALYZE» en la pestaña del plan (filas estimadas frente a reales por nodo; en MariaDB pide confirmación si no es una consulta). El diseñador de esquemas conserva `referenced_schema` de las FKs hacia otro esquema: las escribe como `"esquema"."tabla"`, no las valida contra el esquema local ni las sigue en renombres.

## 5. Riesgos principales

```mermaid
quadrantChart
    title Riesgos (impacto vs probabilidad)
    x-axis Baja probabilidad --> Alta probabilidad
    y-axis Bajo impacto --> Alto impacto
    quadrant-1 Atender primero
    quadrant-2 Vigilar
    quadrant-3 Aceptar
    quadrant-4 Mitigar con pruebas
    DDL sin SHOW CREATE: [0.85, 0.75]
    Separador con $$: [0.75, 0.7]
    Tipos raros en grid: [0.7, 0.5]
    Restore sin superusuario: [0.55, 0.6]
    Hostings sin pdo_pgsql: [0.6, 0.35]
    Tablas sin PK: [0.5, 0.3]
    Regresiones en MariaDB: [0.35, 0.85]
```

1. **Reconstruir DDL sin `SHOW CREATE TABLE`.** Afecta a vista de tabla, diseño, diff y backup. Mitigación: un solo módulo `postgres/ddl.rs` con pruebas de ida y vuelta (crear → leer DDL → recrear → comparar).
2. **Separar sentencias con `$$`.** Un error parte funciones a la mitad. Mitigación: pruebas con funciones plpgsql reales en Rust y TS.
3. **Regresiones en MariaDB/SQLite.** `schema_design.rs` y `transfer.rs` tienen muchas ramas por motor. Mitigación: convertir `if engine == Sqlite` en métodos del `Dialect` antes de agregar PG, y que CI corra la suite de los tres motores.
4. **Tipos no previstos** (PostGIS, extensiones, dominios). Mitigación: mostrarlos como texto de solo lectura.
5. **Permisos en restore**: sin superusuario no se pueden apagar triggers de FK. Mitigación: ordenar por dependencias y usar constraints `DEFERRABLE` cuando existan; avisar al usuario.
6. **Tamaño del cambio**: conviene una PR por fase, todas detrás del motor nuevo, para que `main` siga publicable.

## 6. Qué haría primero

Antes de la fase 1 recomiendo una **fase "−1" de limpieza (≈1 semana)**: mover a `Dialect` / `SchemaIntrospector` las ramas `engine == Sqlite` de `schema_design.rs`, `transfer.rs` y `restore.rs`. Así PostgreSQL se suma implementando métodos, en vez de agregar un tercer `if` en cada lugar, y la lógica de MariaDB queda cubierta por las pruebas existentes.

> **Hecho (cierre antes de 2.0):** `DatabaseManagement` activo en PG: «Nuevo esquema» (`CREATE SCHEMA`) y «Borrar esquema» (`DROP SCHEMA ... CASCADE`) desde el explorador; MariaDB/MySQL ganan «Borrar base de datos». Combo de enums en la rejilla: `get_column_enum_values` lee `pg_enum` en PG y `ENUM(...)` en MariaDB/MySQL, y la rejilla usa una lista propia como editor. Demo con Docker en `docs/demo/postgres/` (PG 17, esquemas `shop` y `geo`) y capturas de PG en los README, tomadas de la app real. Quedan para después de 2.0: particiones y respaldos por directorio, binlog o programados.
