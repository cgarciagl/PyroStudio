# Plan: soporte de SQL Server en PyroStudio

*Plan por fases (diciembre 2026), basado en `main` al commit `24d288d`, con el soporte de PostgreSQL, Oracle y Firebird ya en marcha.*

## 1. Resumen

> **Objetivo:** soporte de **Microsoft SQL Server (2017, 2019, 2022 y 2025, incluyendo Azure SQL / LocalDB)** en PyroStudio 2.0 (conexión, árbol, editor T-SQL, rejilla, diseñador, diagrama ER, volcado, transferencia, herramientas de servidor y túnel PHP). Todo se desarrolla en `main` detrás de un motor nuevo, sin cambiar nada para MariaDB/MySQL, SQLite, PostgreSQL, Oracle ni Firebird.

SQL Server entra con la misma arquitectura multi-motor que Oracle y Firebird: un valor más de `DbEngine` (`DbEngine::SqlServer`, `"sqlserver"` en serde) con su `Dialect`, `DdlRules`, `SchemaIntrospector` y lista de `EngineFeature`. `sqlx` retiró el soporte de MSSQL en 0.7+, así que el backend va **fuera de sqlx**, en `src-tauri/src/db/sqlserver/`, sobre el driver oficial de Microsoft en Rust puro (`mssql-tds`), sin requerir ODBC ni FreeTDS.

**Ventaja clave frente a Oracle y Firebird:** `mssql-tds` es **nativamente asíncrono (`tokio`)**, expone cancelación limpia con `CancelHandle`, timeouts por consulta (`ExecuteOptions`), múltiples resultsets, mensajes `PRINT`/`RAISERROR`, planes estimados y reales (`SET SHOWPLAN_XML` / `SET STATISTICS XML`), y decodifica collations heredadas y tipos de SQL Server 2025 (`json`, `vector`) sin dependencias C del sistema.

## 2. Dónde entra SQL Server

```mermaid
flowchart TB
    UI[Frontend React<br/>capabilitiesStore · sqlDialect.ts · ddl/*]
    UI -->|invoke| CMD[Comandos Tauri / service.rs]
    CMD --> ENG{{DbEngine<br/>MySql · Sqlite · Postgres · Oracle · Firebird · <b>SqlServer</b>}}
    ENG --> DIA[Dialect + DdlRules]
    ENG --> INT[SchemaIntrospector]
    ENG --> FEAT[EngineFeature]
    ENG --> TM[type_mapping.rs<br/>LogicalType]
    CMD --> BK[DatabaseBackend]
    BK --> SQLX[sqlx<br/>MySQL · SQLite · PG]
    BK --> ORA[oracle/ · oracledb]
    BK --> FB[firebird/ · rsfbclient]
    BK --> MSSQL[<b>sqlserver/ backend</b><br/>mssql-tds · Rust puro<br/>async tokio · sin ODBC]
    BK --> TUN[tunnel.rs → PHP]
    TUN -.fase 7.-> P6[<b>pyro_tunnel_mssql.php · pdo_sqlsrv / sqlsrv</b>]
    MSSQL --> DB[(SQL Server 2017–2025<br/>Azure SQL · LocalDB)]
    style MSSQL fill:#fde2c8,stroke:#e8590c
    style P6 fill:#fde2c8,stroke:#e8590c
```

| Pieza | Archivo | Para SQL Server |
|---|---|---|
| Motor | `db/engine.rs` | Agregar `SqlServer` (`"sqlserver"` en serde) |
| Ejecución | `db/backend.rs` | `sqlserver/backend.rs` sobre `mssql-tds` (async `tokio`, sin sqlx ni ODBC) |
| Dialecto | `db/dialect.rs` | `SqlServerDialect`: corchetes `[ident]`, `MERGE`, `OFFSET … FETCH`, `TOP (1)`, `N'…'` |
| Introspección | `db/introspect.rs` | `sqlserver/introspector.rs` sobre vistas de catálogo `sys.*` |
| Tipos | `db/type_mapping.rs` | Parse y render de tipos T-SQL (`nvarchar`, `datetime2`, `datetimeoffset`, `uniqueidentifier`, `bit`, `money`, `xml`, `json`, `vector`) |
| Funciones | `db/features.rs` | Lista nueva, creciendo por fases |
| Editor | `src/services/sqlDialect.ts`, `sqlFormat.ts` | `MSSQL` de `@codemirror/lang-sql`, `transactsql` de `sql-formatter` |
| Separador | `restore.rs`, `sqlStatementExtractor.ts` | `sqlserver/sql.rs` y `sqlServerStatements.ts` con separador de lotes `GO [n]` |
| DDL frontend | `src/services/ddl/` | `sqlServerDdl.ts` |

## 3. Decisiones

### D1. Driver: `mssql-tds` 0.5.0 oficial de Microsoft (decidido en la fase 0)

| | [mssql-tds](https://docs.rs/crate/mssql-tds/latest) `=0.5.0` | [tiberius](https://docs.rs/crate/tiberius/latest) `=0.13.0` |
|---|---|---|
| Mantenimiento | Microsoft (oficial, repositorio `mssql-rs`) | Comunidad / Prisma (mantenimiento lento) |
| ODBC / FreeTDS | No (Rust puro) | No (Rust puro) |
| Async | Sí (`tokio`) | Sí (`tokio` + `tokio-util::compat`) |
| Cancelar consulta larga | **Pasa** (`CancelHandle`, conexión sigue viva) | **Falla** (`Never got a DONE token acknowledging the Attention signal`) |
| Timeout por consulta | **Sí** (`ExecuteOptions`) | Manual sobre stream |
| Mensajes `PRINT` / `RAISERROR` | **Sí** (`take_info_messages()`) | No en `QueryStream` |
| Múltiples resultsets + conteos | **Sí** (`StatementResult::Rows` / `NoRows`) | Solo filas en `QueryStream` |
| SQL Server 2025 (`json`, `vector`) | **Sí** (`ColumnValues::Json`, `Vector`) | No nativo |
| Collations heredadas (1252, 1251, 936, 932, 1253) | **Pasa** | Pasa |
| Streaming 200 000 filas | **~42–49 ms** (primera fila ~0,5 ms) | ~96 ms |
| Transportes Windows | TCP, Memoria compartida (`lpc:`), Named Pipes (`np:`), SQL Browser, LocalDB, SSPI/Kerberos | TCP, Named Pipes, SQL Browser, winauth |
| Resultado fase 0 | **0 fallas** en SQL Server 2017, 2019, 2022 y 2025 | Descartado (falla cancelación y sin `PRINT`/2025) |

Ver la nota «Hecho» de la fase 0 para el detalle completo. La versión se fija con `=0.5.0` en `src-tauri/Cargo.toml` hasta que el crate alcance 1.0 y su API se estabilice.

### D2. Esquema = nivel «database» de PyroStudio (como PostgreSQL y Oracle)

SQL Server tiene dos niveles jerárquicos debajo de la instancia: **base de datos** (`AdventureWorks`, `ventas`, `master`) y **esquema** (`dbo`, `sales`, `hr`). Igual que en PostgreSQL (ver sección 3 de `docs/POSTGRESQL_PLAN.md`):

```mermaid
flowchart LR
    C["Perfil: host, puerto 1433,<br/>usuario, <b>base de datos = ventas</b>"] --> S1["dbo (nivel 'database' de Pyro)"]
    C --> S2["contabilidad"]
    C --> S3["auditoria"]
    S1 --> T1[clientes]
    S1 --> T2[pedidos]
    S2 --> T3[polizas]
```

- En el perfil se elige la **base de datos** (por omisión `master` si no se indica). Dentro de esa conexión, el árbol muestra los **esquemas** visibles (`dbo` y esquemas de usuario) como el nivel «database» de PyroStudio.
- Las tablas se califican siempre como `[esquema].[tabla]`, lo que encaja sin cambios con `qualify_table(db, table)`, pestañas, favoritos, workspaces (`.pyrows`), diagrama ER, comparador de esquemas y transferencias.
- Esquemas de sistema ocultos por defecto: `sys`, `INFORMATION_SCHEMA`, `guest`, `db_owner`, `db_accessadmin`, `db_securityadmin`, `db_ddladmin`, `db_backupoperator`, `db_datareader`, `db_datawriter`, `db_denydatareader`, `db_denydatawriter`.
- En la fase 2 se habilita el selector «Cambiar base de datos» (como en PostgreSQL) para cambiar a otra base de la misma instancia sin crear otro perfil.

### D3. Versión mínima: SQL Server 2017 (14.0)

- Se lee `SERVERPROPERTY('ProductVersion')` y `SERVERPROPERTY('Edition')` al conectar.
- SQL Server 2017+ incluye `OFFSET … FETCH`, `STRING_AGG`, `TRY_CONVERT`, `DROP IF EXISTS`, `sys.dm_exec_*`, JSON (`OPENJSON`), y soporte oficial de imágenes Linux en Docker para CI.
- Las versiones anteriores (2012/2014/2016) no se prueban en CI, aunque muchas consultas básicas funcionarán; las capacidades de SQL Server 2025 (`json` nativo, `vector`) se detectan por versión mayor (`>= 17`).

### D4. Identificadores, corchetes y mayúsculas/minúsculas

- SQL Server cita identificadores con corchetes `[nombre]` (escapando `]` como `]]`), que funciona siempre sin depender de `QUOTED_IDENTIFIER`.
- La sensibilidad a mayúsculas/minúsculas depende de la **collation** de la base (`CI` por defecto vs `CS`). PyroStudio siempre cita los nombres leídos del catálogo tal cual llegan, y no fuerza mayúsculas (a diferencia de Oracle/Firebird).

### D5. Separador de lotes `GO`

- En T-SQL, `GO` (o `GO 5`) **no es una sentencia SQL** sino un separador de lotes del cliente (el servidor devuelve error `102: Incorrect syntax near 'GO'`, confirmado en la fase 0).
- A diferencia de otros motores, un lote de T-SQL puede contener múltiples sentencias separadas por `;` o saltos de línea, `CREATE PROCEDURE/VIEW/FUNCTION/TRIGGER` (que **deben** ser la única sentencia de su lote), `BEGIN … END`, variables `DECLARE @x` que viven solo dentro del lote, y bloques `TRY … CATCH`.
- Por eso `sqlserver/sql.rs` y `src/services/sqlServerStatements.ts` dividen los scripts por líneas `GO [n]` (fuera de comentarios `--`, `/* … */` anidados y cadenas `'…'` / `N'…'`), enviando cada lote íntegro al servidor.

### D6. Transacciones, DDL y solo lectura

- SQL Server trabaja en **autocommit** por defecto (`IMPLICIT_TRANSACTIONS OFF`), y el **DDL es transaccional** (`BEGIN TRAN; CREATE TABLE …; ROLLBACK` deshace tabla y datos, confirmado en la fase 0).
- Transacciones manuales usan `BEGIN TRANSACTION`, `COMMIT TRANSACTION` y `ROLLBACK TRANSACTION` sobre una conexión dedicada del pool (igual que MySQL/PostgreSQL).
- SQL Server no tiene un flag nativo `SET SESSION READ ONLY`; el modo solo lectura se aplica con la lista blanca estricta de `read_only.rs` (rechazando `INSERT`, `UPDATE`, `DELETE`, `MERGE`, `EXEC`/`EXECUTE`, `TRUNCATE`, `CREATE`, `ALTER`, `DROP`, `GRANT`, `REVOKE`, `BULK INSERT`, `SELECT … INTO`, etc.) y `ApplicationIntent=ReadOnly` cuando el servidor usa Always On.

### D7. Cifrado TLS y autenticación

- `mssql-tds` negocia TLS por defecto (`EncryptionSetting::Required`).
- En redes locales y Docker es habitual tener certificados autofirmados; el perfil expone la opción de TLS (y `TrustServerCertificate`, activable en desarrollo y desactivable para verificación estricta con CA en producción/Azure SQL).
- Comportamiento actual (`sqlserver/connect.rs`): la conexión **siempre** va cifrada (`Required`). Con TLS desactivado en el perfil se confía en el certificado del servidor (como SSMS con autofirmados); con TLS activado y «verificar certificado» se valida contra los certificados del sistema. El archivo de CA propio del perfil todavía no se usa en SQL Server (`mssql-tds` solo ofrece fijar el certificado exacto del servidor, que es otra cosa).
- Autenticación: **SQL Server Authentication** (usuario y contraseña, en todas las plataformas) y **Windows / Integrated Authentication (SSPI / Kerberos)** en fase 1/2 para conexiones corporativas y LocalDB en Windows.

### D8. Túnel PHP con `pdo_sqlsrv` / `sqlsrv`

- En fase 7, `tunnel/pyro_tunnel_mssql.php` usará `pdo_sqlsrv` (driver oficial de Microsoft para PHP, con fallback informativo si falta la extensión). Puerto por defecto `['1433']`.

## 4. Fases

```mermaid
flowchart LR
    F0[F0 Prueba del driver ✓] --> F1[F1 Conexión y editor]
    F1 --> F2[F2 Explorador, rejilla y tipos]
    F2 --> F3[F3 Edición y diseñador]
    F3 --> F4[F4 ER, IA y EXPLAIN XML]
    F4 --> BETA{{SQL Server beta}}
    BETA --> F5[F5 Volcado y transferencia]
    BETA --> F6[F6 Herramientas de servidor]
    F5 --> F7[F7 Túnel PHP pdo_sqlsrv]
    F6 --> F8[F8 Pulido y fin de la beta]
    F7 --> F8
    style F0 fill:#d3f9d8,stroke:#2b8a3e
    style BETA fill:#d3f9d8,stroke:#2b8a3e
```

| Fase | Frente a Oracle / Firebird | Por qué |
|---|---|---|
| F0 Driver | **menor** | `mssql-tds` 0.5 pasó 100 % en el primer intento, sin parches |
| F1 Conexión y editor | **menor** | Async nativo (`tokio`), `CancelHandle`, `GO` splitter más simple que `SET TERM` / PL/SQL |
| F2 Explorador y tipos | igual | Catálogo `sys.*` limpio y rápido (~10 ms); tipos CLR/espaciales con `.ToString()` |
| F3 Diseñador | medio-alto | `IDENTITY`, constraints con nombre (`DEFAULT`, `CHECK`, `PK`, `FK`), `sp_rename` para renombrar columnas/tablas |
| F4 ER, IA, EXPLAIN | igual | `SET SHOWPLAN_XML` (estimado) y `SET STATISTICS XML` (real) ya validados en fase 0 |
| F5 Volcado y transferencia | medio | `SET IDENTITY_INSERT ON/OFF`, literales `N'…'` y `0x…`, `MERGE` / parámetros nativos |
| F6 Servidor | medio | DMVs ricas (`sys.dm_exec_requests`, `sys.dm_os_waiting_tasks`, `sys.dm_tran_locks`, `sys.dm_exec_query_stats`) con permisos `VIEW SERVER STATE` |
| F7 Túnel | igual | `pyro_tunnel_mssql.php` con `pdo_sqlsrv` |
| F8 Pulido y E2E | igual | Demo Docker con SQL Server 2022 y capturas es/en |

### Fase 0. Prueba corta del driver · riesgo alto (decide todo lo demás)

Un ejemplo aislado en `spikes/sqlserver-driver/` contra `mcr.microsoft.com/mssql/server:2017`, `:2019`, `:2022` y `:2025` (Linux Docker) y SQL Server 2022 + LocalDB (Windows), comparando `mssql-tds` 0.5 y `tiberius` 0.13:

- [x] Conectar con TLS (`EncryptionSetting::Required`) y usuario SQL.
- [x] Leer **cualquier tipo como texto**: `bit`, `tinyint` a `bigint`, `decimal(38,12)`, `numeric(18,4)`, `money`, `smallmoney`, `real`, `float`, `date`, `time(7)`, `datetime`, `smalldatetime`, `datetime2(7)` min/max, `datetimeoffset(7)`, `char`/`varchar`/`nchar`/`nvarchar`, `max` de 2 MB, `binary`/`varbinary`, `uniqueidentifier`, `xml`, `sql_variant`, `rowversion`, `hierarchyid`, `geography`, `geometry`, más `json` y `vector(3)` en SQL Server 2025.
- [x] Collations con páginas de código heredadas (1252, 1251, 936, 932, 1253) y tipos `text`, `ntext`, `image`.
- [x] Leer filas en streaming sin cargar todo en memoria (200 000 filas).
- [x] Paginación con `OFFSET … FETCH`.
- [x] Errores con número, estado, clase, línea y procedimiento (`RAISERROR`, `THROW`, sintaxis, división por cero); la conexión sigue viva.
- [x] Lotes con múltiples resultsets, conteos de filas afectadas, mensajes `PRINT` y procedimientos con `RETURN` y `OUTPUT`.
- [x] Confirmar que `GO` debe separarlo el cliente.
- [x] Transacciones y rollback de DDL + datos.
- [x] Catálogo `sys.columns` + `sys.all_objects` + `sys.schemas` + `sys.types`.
- [x] Plan estimado (`SET SHOWPLAN_XML ON`) y plan real (`SET STATISTICS XML ON`).
- [x] Cancelar una consulta larga sin cerrar la conexión, y timeout por consulta.
- [x] Varias conexiones en paralelo (`tokio::spawn`).
- [x] Compila sin ODBC ni FreeTDS en Windows, Linux y macOS (`.github/workflows/sqlserver-spike.yml`).
- [x] **Decisión D1** anotada aquí.

> **Hecho (fase 0, 2026-12-15, commit `f423752`). Decisión D1: `mssql-tds` `=0.5.0` (driver oficial de Microsoft).**
> Probado en CI contra SQL Server 2017, 2019, 2022 y 2025 en Linux; compilación sin ODBC verificada en Windows, Linux y macOS.
>
> **`mssql-tds` 0.5.0: 0 fallas en todas las versiones.**
> - Conecta con TLS (`encrypt=TRUE`, TDS 7.4) en 13–69 ms.
> - Todos los tipos llegan correctamente, incluidos `decimal(38,12)`, `datetimeoffset(7)`, `sql_variant`, `xml`, `varchar` en 5 páginas de código distintas, `text`/`ntext`/`image`, `max` de 2 MB y los tipos nuevos de SQL Server 2025 (`json` y `vector(3)`).
> - Streaming de 200 000 filas en 42–49 ms (primera fila en ~0,5 ms).
> - Errores con número, estado, clase, línea y procedimiento; la conexión sigue viva.
> - Múltiples resultsets, filas afectadas por sentencia y mensajes `PRINT` / `RAISERROR` (`take_info_messages()`).
> - `SET SHOWPLAN_XML` y `SET STATISTICS XML` listos para la fase 4.
> - Cancelación con `CancelHandle` y timeout con `ExecuteOptions`: cortan limpiamente y dejan la conexión viva.
> - Catálogo `sys.columns` (1 235–1 281 columnas) en 9–13 ms; 8 conexiones paralelas con `WAITFOR DELAY '00:00:01'` en ~1,0–1,2 s.
>
> **Windows (2026-12-16, commit `2e2f82d`, SQL Server 2022 + LocalDB 2025):** con la cuenta de Windows (`TdsAuthenticationMethod::SSPI`, NTLM) conecta por TCP (`tcp:localhost,1433`), memoria compartida (`localhost`, `.`, `lpc:.`), canalización (`np:\\.\pipe\sql\query`) y LocalDB (`(localdb)\MSSQLLocalDB`, que el driver arranca solo), en 13 a 31 ms. La prueba completa por TCP con usuario SQL también pasa en Windows. TDS 8 estricto queda sin probar: necesita un certificado configurado en el servidor.
>
> **`tiberius` 0.13.0, descartado.** Falla al cancelar una consulta larga (`Protocol error: Never got a DONE token acknowledging the Attention signal`), no expone `PRINT` ni conteos por sentencia en `QueryStream`, y no soporta `json`/`vector` de SQL Server 2025.

### Fase 1. Conexión y editor de consultas · riesgo medio

- [x] `DbEngine::SqlServer` (`"sqlserver"` en serde), `SqlServerDialect`, `sqlserver/{mod,connect,backend,row,sql,introspector}.rs` sobre `mssql-tds = "=0.5.0"`. SSH igual que los demás (es TCP).
- [x] Pool propio asíncrono de `TdsClient` (descartar conexiones rotas tras error de transporte, reconectar bajo demanda, `CancelHandle` registrado por `query_id` para cancelación instantánea).
- [x] `ConnectionModal` / `useConnectionForm.ts`: motor SQL Server, puerto por defecto `1433`, campo de base de datos (por omisión `master`), opción TLS / `TrustServerCertificate` y autenticación integrada (SSPI) dejando el usuario vacío.
- [x] `capabilities.rs`: variante `SqlServer`, lectura de `SERVERPROPERTY('ProductVersion')` y `SERVERPROPERTY('Edition')`.
- [x] Ejecución, scripts por lotes (`GO`), streaming, transacciones manuales (`BEGIN TRAN` / `COMMIT` / `ROLLBACK`), mensajes `PRINT` en el panel de mensajes y cancelación con `CancelHandle`.
- [x] Paginación de la rejilla con `OFFSET n ROWS FETCH NEXT m ROWS ONLY` (requiere `ORDER BY`; cuando no hay orden pedido, ordena por PK o `(SELECT NULL)`).
- [x] Editor: dialecto `MSSQL` de CodeMirror (`@codemirror/lang-sql`), formateador `transactsql` (`sql-formatter`), consulta inicial sobre `sys.tables`.
- [x] **Separador de lotes** (`sqlserver/sql.rs` y `src/services/sqlServerStatements.ts`): separa por `GO [n]` en su propia línea, respetando comentarios `--`, `/* … */` anidados, cadenas `'…'` / `N'…'` y corchetes `[…]`. Mismas pruebas unitarias en Rust y TypeScript.
- [x] `safe_mode.rs` / `read_only.rs`: reconocer `MERGE`, `EXEC` / `EXECUTE`, `TRUNCATE`, `BULK INSERT`, `DBCC`, `BACKUP`, `RESTORE`, `SELECT … INTO`, `RECONFIGURE`, `SHUTDOWN`.
- [x] Internacionalización completa `es` / `en` para las nuevas cadenas de conexión y motor.

> **Hecho (fase 1, 2026-12-15).** Implementados el backend asíncrono en `src-tauri/src/db/sqlserver/` sobre `mssql-tds = "=0.5.0"`, `SqlServerDialect`, `SqlServerIntrospector` base sobre `sys.*`, separador de lotes `GO [n]` espejo en Rust y TypeScript, soporte en el editor (`MSSQL` + `transactsql`), formulario de conexión e i18n `es`/`en`. Verificado con 708/708 pruebas unitarias Rust (`cargo test --lib`), 129/129 archivos Vitest (740/740 pruebas) y `pnpm run build` en verde. Pendientes: completar tipos/rejilla y selector de base de datos en fase 2, más pruebas de integración en vivo en CI.

### Fase 2. Explorador, rejilla y tipos · riesgo medio

- [x] `sqlserver/introspector.rs` completo sobre `sys.schemas`, `sys.tables`, `sys.views`, `sys.columns`, `sys.types`, `sys.default_constraints`, `sys.key_constraints`, `sys.indexes` + `sys.index_columns`, `sys.foreign_keys` + `sys.foreign_key_columns`, `sys.triggers`, `sys.procedures`, `sys.sql_modules`, `sys.sequences`, `sys.extended_properties` (`MS_Description`); autocompletado.
- [x] Selector «Cambiar base de datos» en la barra lateral (como PostgreSQL) listando `sys.databases` accesibles.
- [x] Síntesis de `CREATE TABLE` (`get_table_ddl`) desde el catálogo `sys.*` (con PK, FKs, índices y estadísticas de `sys.dm_db_partition_stats`); lo reutiliza la fase 5.
- [x] Rejilla y `CellInspectorDrawer` (incluyendo `browse_select_list` con `.ToString()` para `hierarchyid`, `geography` y `geometry`):

| Tipo SQL Server | Se muestra | Edición |
|---|---|---|
| `bit` | booleano | casilla |
| `tinyint`, `smallint`, `int`, `bigint` | número | número |
| `decimal(p,s)`, `numeric(p,s)`, `money`, `smallmoney` | texto exacto | texto |
| `real`, `float` | número | número |
| `date`, `time(n)`, `datetime`, `smalldatetime`, `datetime2(n)` | fecha / hora / fecha y hora | igual |
| `datetimeoffset(n)` | texto con zona (`±HH:MM`) | texto |
| `char`, `varchar`, `nchar`, `nvarchar`, `text`, `ntext` | texto | texto / inspector |
| `binary`, `varbinary`, `image`, `rowversion`/`timestamp` | hex (`0x…`) | hex (`rowversion` solo lectura) |
| `uniqueidentifier` | UUID | texto UUID |
| `xml`, `json` (2025) | texto XML / JSON | inspector XML / JSON |
| `sql_variant` | texto según tipo subyacente | solo lectura |
| `hierarchyid`, `geography`, `geometry` | texto (`.ToString()` en consulta de browse) | solo lectura |
| `vector(n)` (2025) | arreglo JSON `[…]` | texto |
| Columnas calculadas (`is_computed = 1`) | según su tipo, solo lectura | — |

- [x] Filas sin PK: `UPDATE TOP (1)` / `DELETE TOP (1) FROM [esquema].[tabla] WHERE <fila completa>` (SQL Server soporta `TOP (1)` en `UPDATE` y `DELETE`).
- [x] `src/utils/columnTypes.ts`: clasificar los tipos de SQL Server (`money`, `smallmoney`, `bit`, `rowversion`, `sql_variant`, `hierarchyid`, `geography`, `geometry`).

> **Hecho (fase 2, 2026-12-15).** Catálogo `sys.*` con `browse_select_list` para CLR, síntesis completa de DDL con FKs/índices/estadísticas, selector de base de datos en `Sidebar.tsx` y `db/connection.rs`, edición `UPDATE/DELETE TOP (1)` con literales Unicode, y clasificación de tipos en `columnTypes.ts`.

### Fase 3. Edición de datos y diseño de tablas · riesgo alto

- [x] `update_cell` / `delete_row` / `insert_row` / `EditRecordModal` con literales Unicode `N'…'`, hex `0x…`, `uniqueidentifier`, `bit` (`0`/`1`) y manejo de `IDENTITY`.
- [x] `DdlRules` de SQL Server: `ALTER TABLE … ADD …`, `ALTER COLUMN …`, `DROP COLUMN …`, `EXEC sp_rename 'esquema.tabla.col', 'nueva', 'COLUMN'`, `EXEC sp_rename 'esquema.tabla', 'nueva'`.
- [x] Restricciones con nombre (`sys.default_constraints`): `sqlServerDdl.ts` detecta y elimina el `DEFAULT` constraint antes de `ALTER COLUMN` y lo recrea si se especifica.
- [x] `IDENTITY(seed, increment)`: se crea en columnas nuevas (`IDENTITY(1,1)`); `changesAutoIncrement: false` impide convertir una columna existente en `IDENTITY`.
- [x] Comentarios de columna con `sp_addextendedproperty` / `sp_updateextendedproperty` (`MS_Description`) en `sqlServerDdl.ts`.
- [x] `type_mapping.rs`: parse y render completo de tipos SQL Server.
- [x] `src/services/ddl/sqlServerDdl.ts` y presets (`BIGINT IDENTITY(1,1)`, `NVARCHAR(50)`, `UNIQUEIDENTIFIER` + `NEWID()`).
- [x] Gestor de índices base: `CLUSTERED` / `NONCLUSTERED`, `UNIQUE` (`SqlServerDialect::create_index` / `drop_index`).

### Fase 4. Diagrama ER, IA y EXPLAIN XML · riesgo medio → **SQL Server beta**

- [x] Diagrama ER: usa `sqlserver/introspector.rs` por esquema (y referencias cruzadas entre esquemas de la misma base).
- [x] IA: prompt específico de T-SQL (`TOP (n)` / `OFFSET … FETCH`, corchetes `[…]`, `N'…'`, vistas `sys.*`, reglas de solo lectura).
- [x] `EXPLAIN`:
  - Plan estimado con `SET SHOWPLAN_XML ON` (sin ejecutar la consulta) y parser de `<ShowPlanXML>` (`RelOp`, costo estimado, filas estimadas, aviso de `<MissingIndexes>`) en `db/explain.rs`.
  - [x] Plan real (`AnalyzeExecution`) con `SET STATISTICS XML ON` en `db/explain.rs` y activado en `features.rs`.
  - [x] Corregido el 18 dic 2026: el botón «Ejecutar con ANALYZE» no se mostraba para SQL Server y el resultado no traía telemetría por operador. Ahora `analyze_sqlserver` (`db/explain.rs`) admite una sola sentencia SELECT, WITH, INSERT, UPDATE, DELETE o MERGE, la ejecuta dentro de `BEGIN TRANSACTION` … `ROLLBACK` (como PostgreSQL y Oracle) y ejecuta siempre `SET STATISTICS XML OFF`, de modo que la sesión no vuelve al pool con el plan activado aunque la consulta falle. `sqlserver::plan::analyze_result` lee `<RunTimeCountersPerThread>` (filas y ejecuciones sumadas por hilo, tiempo del hilo más lento) y compara con `EstimateRows × (1 + EstimateRebinds + EstimateRewinds)`. Prueba: `actual_plans_report_operators_and_roll_back`.
- [x] README en español e inglés actualizado con SQL Server.

**Con las fases 0 a 4 hay una «SQL Server beta».** La versión, el tag y la release los hace Carlos.

### Fase 5. Volcado, restauración y transferencia · riesgo medio

- [x] Volcado lógico `.sql` y restauración por lotes `GO` (`sqlserver/dump.rs`, 17 dic 2026). El DDL se sintetiza desde `sys.*`: secuencias, funciones que usan las columnas calculadas, defaults y checks (antes de las tablas), tablas con `IDENTITY`, columnas calculadas, `ROWGUIDCOL`, `SPARSE`, intercalación distinta a la de la base, defaults con nombre y llave primaria; datos en lotes `GO` de hasta 1 000 filas con `SET IDENTITY_INSERT` protegido por `TRY/CATCH` (literales `N'…'`, `0x…`, `datetime` con `T`), leídos por llave (keyset) dentro de una transacción `REPEATABLE READ`; `DBCC CHECKIDENT` y `ALTER SEQUENCE … RESTART` para seguir donde iban; luego `UNIQUE`, índices (incluidos, filtrados, columnstore, deshabilitados), `CHECK`, llaves foráneas, vistas y rutinas en orden de dependencias, triggers y comentarios `MS_Description`. Con «borrar antes» se quitan también las llaves foráneas que apuntan a cada tabla. Todo va calificado con el esquema y la cabecera `-- Source schema: [x]` permite restaurar en otro esquema: la restauración crea el esquema si se pide, rechaza uno inexistente y cambia `[x].` y `x.` por el destino (sin tocar los valores de los `INSERT`). Avisa y omite módulos cifrados e índices XML/espaciales; las tablas temporales y en memoria se respaldan como tablas normales. Prueba en vivo de ida y vuelta: `sqlserver_dump_restores_into_another_schema`.
- [x] Transferencia SQL Server ↔ MariaDB/MySQL ↔ PostgreSQL ↔ SQLite ↔ Oracle ↔ Firebird (`limit_clause` con `OFFSET 0 ROWS FETCH NEXT`, `DBCC CHECKIDENT` en `Dialect::sync_sequence`, mapeo de tipos en `type_mapping.rs`).
- [x] Importación y exportación Excel en SQL Server (`excel/importer.rs` con mapeo de tipos SQL Server y límite de 2 000 parámetros).
  - Corregido el 17 dic 2026: el backend directo no tenía transacciones ni parámetros, así que la importación caía en la ruta de MySQL (`INSERT IGNORE`, `ON DUPLICATE KEY`) y fallaba. Ahora `SqlServerBackend` implementa `begin_transaction` y `execute_params` (parámetros incrustados como literales con `N'…'` y `0x…`), las tablas nuevas usan el DDL de SQL Server, los valores de columnas `IDENTITY` entran con `SET IDENTITY_INSERT` (`Dialect::explicit_identity_wrapper`) y el `MERGE` lleva su `;` final.
  - Por el túnel HTTP solo se ofrecen los modos Agregar, Copiar y Reemplazar (lotes de 1 000 filas con `IDENTITY_INSERT`).
- [x] Transferencia con columnas `IDENTITY`: `sql::insert_rows_batch` parte en lotes de 1 000 filas (límite de `VALUES`) dentro de una transacción con `SET IDENTITY_INSERT` y deshace todo si un lote falla.

### Fase 6. Herramientas de servidor · riesgo medio (depende de permisos)

En SQL Server las DMVs de instancia requieren `VIEW SERVER STATE` (o `VIEW DATABASE STATE` en Azure SQL / alcance de base). Se detectan al conectar, como en Oracle y Firebird.

| EngineFeature | En SQL Server | Permiso |
|---|---|---|
| ProcessList | `sys.dm_exec_sessions` + `sys.dm_exec_requests` + `sys.dm_exec_sql_text`; terminar con `KILL <spid>` | `VIEW SERVER STATE` / `ALTER ANY CONNECTION` |
| Dashboard / HealthMonitor | `sys.dm_os_performance_counters`, `sys.dm_os_sys_memory`, `sys.dm_io_virtual_file_stats`, conexiones activas | `VIEW SERVER STATE` |
| SlowQueryAnalyzer | `sys.dm_exec_query_stats` + `sys.dm_exec_sql_text` (top por CPU, duración y lecturas lógicas) | `VIEW SERVER STATE` |
| LocksInspector | `sys.dm_tran_locks` + `sys.dm_os_waiting_tasks` + cadena de bloqueo (`blocking_session_id`) | `VIEW SERVER STATE` |
| Routines | procedimientos almacenados, funciones escalares/de tabla, triggers (`sys.sql_modules`) | ninguno |
| Sequences | `sys.sequences` | ninguno |
| Users | logins de servidor (`sys.server_principals`), usuarios de base (`sys.database_principals`), roles (`sys.database_role_members`) y `sys.database_permissions` | `ALTER ANY USER` / `db_securityadmin` |
| DatabaseManagement | `CREATE DATABASE` / `DROP DATABASE` (desde conexión con permiso) | `CREATE ANY DATABASE` / `dbcreator` |
| TableMaintenance | `ALTER INDEX … REBUILD` / `REORGANIZE`, `UPDATE STATISTICS`, `DBCC CHECKTABLE` | dueño / `db_ddladmin` |
| AnalyzeExecution | `SET STATISTICS XML ON` (fase 4) | `SHOWPLAN` |
| No aplican | `Events` (SQL Agent es un servicio aparte), `StorageEngines`, `FileBackup` | — |

- [x] Módulos de servidor implementados y activados en `features.rs`: `AnalyzeExecution`, `Sequences` (`sys.sequences`), `Routines` (`sys.objects` + `sys.sql_modules` + `sys.parameters`), `TableMaintenance` (`UPDATE STATISTICS`, `ALTER INDEX ALL ... REBUILD`, `DBCC CHECKTABLE`), `ProcessList`, `LocksInspector`, `SlowQueryAnalyzer`, `Dashboard`, `HealthMonitor` y `Users` dinámico (`HAS_PERMS_BY_NAME` / `IS_SRVROLEMEMBER` / `IS_MEMBER` en `sqlserver/users.rs`).

### Fase 7. Túnel PHP con `pdo_sqlsrv` · riesgo medio

- [x] `tunnel/pyro_tunnel_mssql.php` con `pdo_sqlsrv` (mismo protocolo binario PyroTunnel v1 y reglas de seguridad que `pyro_tunnel_fb.php`, sintaxis verificada con `php -l`).
- [x] `PYRO_DEFAULT_ALLOWED_DB_PORTS = ['1433']`; soporte de `Encrypt` y `TrustServerCertificate`.
- [x] Integración en `tunnel_script.rs` y `SaveTunnelScriptModal.tsx`.
- [x] Corregido el 17 dic 2026: el script se reescribió sobre `pdo_sqlsrv` con `MultipleActiveResultSets=false` (con MARS la transacción se deshacía, error 3997), modo solo lectura, cancelación con `KILL` y tipos correctos; la pantalla de conexión ahora ofrece «Túnel HTTP» para SQL Server y Ajustes permite guardar el script. Pruebas: `tunnel/tests/tunnel_mssql_test.php` y `sqlserver_tunnel_backend_satisfies_contract`.
- [x] Mensaje claro si falta la extensión `pdo_sqlsrv` o el ODBC Driver de Microsoft en el servidor PHP (error 203).

### Fase 8. Pulido y fin de la beta · riesgo bajo

- [x] (Código listo. `IndexAdvisor` se activó en `features.rs` el 2026-12-17 tras probarlo contra SQL Server 2022: detecta índices redundantes por prefijo y FK sin índice, y sus `CREATE INDEX` / `DROP INDEX […] ON [esquema].[tabla]` se ejecutan sin error. `SchemaDiff` se activó el 2026-12-18: la migración ya es T-SQL (`ALTER COLUMN tipo NULL|NOT NULL`, la restricción `DEFAULT` se quita buscándola en `sys.default_constraints` y se vuelve a crear con `ADD DEFAULT … FOR`, también antes de `DROP COLUMN`), califica cada tabla con el esquema destino, compara las claves primarias por su papel y no por su nombre autogenerado (`PK__t__…`), reescribe la cabecera de las vistas (`CREATE OR ALTER VIEW [destino].[v]`, con `[origen].` y `origen.` llevados al destino), usa `DROP INDEX […] ON [esquema].[tabla]` y separa cada sentencia con `GO`. Prueba en vivo: `schema_diff_migration_brings_the_target_in_line`. Las rutinas y triggers se listan en la comparación, pero la migración no los genera (igual que en los demás motores). `DatabaseReports`, `DatabaseAgent` y `DatabaseManagement` siguen sin probar.

  El diseñador de tablas también genera T-SQL desde esa fecha (`ModifyColumn::TSql`, `ColumnRename::SpRename`): tablas calificadas con el esquema, `sp_rename` para columnas y tablas, comentarios como `MS_Description`, clave primaria nueva `PK_<tabla>` y borrado por su nombre real, `BEGIN TRANSACTION` / `COMMIT TRANSACTION`. Se niega a añadir o quitar `IDENTITY` de una columna existente (SQL Server no lo permite) y lleva `RESTRICT` a `NO ACTION`. Prueba en vivo: `table_designer_changes_apply_in_the_schema`.) `advisor.rs` (sintaxis `[…]`, calificación de esquema y `DROP INDEX […] ON [esquema].[tabla]`), `masking.rs`, `test_data.rs` (`SELECT DISTINCT TOP (N)`), `diff.rs` (`sys.views` + `sys.sql_modules`), `migration.rs` (`NO ACTION`, `CREATE OR ALTER VIEW`, `BEGIN TRANSACTION;`) con sintaxis T-SQL.
- [x] Demo con Docker en `docs/demo/sqlserver/docker-compose.yml` (SQL Server 2022).
- [x] Pruebas E2E con el binario Tauri (`scripts/e2e/sqlserver-e2e.mjs`), como Oracle.
- [x] Job `sqlserver-integration` en `ci.yml` contra SQL Server 2022 y limpieza de `spikes/sqlserver-driver`.
- [x] README en español e inglés actualizados con SQL Server.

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
    API pre-1.0 de mssql-tds: [0.55, 0.55]
    Default constraints en ALTER: [0.75, 0.6]
    Separador GO y lotes: [0.6, 0.55]
    TLS autofirmado y Azure SQL: [0.7, 0.5]
    Permisos VIEW SERVER STATE: [0.75, 0.35]
    Regresiones otros motores: [0.25, 0.85]
    Hosting PHP sin pdo_sqlsrv: [0.8, 0.3]
```

1. **API pre-1.0 de `mssql-tds`.** El crate está en `0.5.0`. Mitigación: fijar `=0.5.0` y aislar todo su uso dentro de `src-tauri/src/db/sqlserver/`.
2. **Restricciones `DEFAULT` en `ALTER COLUMN` / `DROP COLUMN`.** SQL Server bloquea cambios en columnas que tienen `DEFAULT` con nombre. Mitigación: consultar `sys.default_constraints` y recrearlas dentro de la misma transacción DDL en fase 3.
3. **Separador `GO` y lotes T-SQL.** `CREATE PROCEDURE/VIEW/TRIGGER` exige ser la primera sentencia de su lote. Mitigación: pruebas espejo en Rust y TypeScript con scripts reales.
4. **TLS autofirmado en local vs estricto en Azure SQL.** Mitigación: exponer `TrustServerCertificate` en el perfil de conexión con mensaje claro en caso de error de certificado.
5. **Regresiones en los otros motores.** Mitigación: todo detrás de `DbEngine::SqlServer` y CI corriendo los seis motores.
6. **Hosting PHP sin `pdo_sqlsrv`.** Los hostings Linux compartidos rara vez traen el driver de Microsoft; el script lo detecta y avisa al instante.

## 6. Cómo se prueba

- Local y CI:
  ```bash
  docker run -d --name mssql22 -e ACCEPT_EULA=Y -e 'MSSQL_SA_PASSWORD=PyroPass1!' \
    -p 1433:1433 mcr.microsoft.com/mssql/server:2022-latest
  ```
- Variables de entorno para pruebas de integración: `PYRO_TEST_MSSQL_HOST`, `PYRO_TEST_MSSQL_PORT`, `PYRO_TEST_MSSQL_USER`, `PYRO_TEST_MSSQL_PASS`, `PYRO_TEST_MSSQL_DB` (ver `spikes/sqlserver-driver/README.md`).
- Matriz de versiones en CI: SQL Server 2017, 2019, 2022 y 2025 en Linux; en Windows, pruebas adicionales de autenticación integrada (SSPI), memoria compartida, canalizaciones con nombre y LocalDB.
