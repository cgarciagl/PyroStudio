# Plan: soporte de Firebird en PyroStudio

*Plan por fases (diciembre 2026), basado en `main` al commit `212a8c5`, con el soporte de Oracle ya terminado.*

## 1. Resumen

> **Objetivo:** soporte de **Firebird 4 y 5** en PyroStudio 2.0 (conexión, árbol, editor, rejilla, diseñador, diagrama ER, volcado, transferencia, herramientas de servidor y túnel PHP). Todo se desarrolla en `main` detrás de un motor nuevo, sin cambiar nada para MariaDB/MySQL, SQLite, PostgreSQL ni Oracle.

Firebird entra igual que Oracle: un valor más de `DbEngine` con su `Dialect`, `DdlRules`, `SchemaIntrospector` y lista de `EngineFeature`. sqlx no soporta Firebird, así que el backend va **fuera de sqlx**, como `db/oracle/`, y reutiliza lo que Oracle ya resolvió: pool propio, autocommit emulado, llamadas síncronas en `spawn_blocking`, separador de scripts propio, nombres en MAYÚSCULAS (`transfer::target_case`) y permisos detectados al conectar.

**Diferencia con Oracle:** Ragnos no soporta Firebird, así que «Generar dataset Ragnos» no aplica (ver D7). Se calcula un **60 a 65 % del esfuerzo de Oracle**: el volcado cuesta más (no hay `DBMS_METADATA`) y las herramientas de servidor menos.

## 2. Dónde entra Firebird

```mermaid
flowchart TB
    UI[Frontend React<br/>capabilitiesStore · sqlDialect.ts · ddl/*]
    UI -->|invoke| CMD[Comandos Tauri / service.rs]
    CMD --> ENG{{DbEngine<br/>MySql · Sqlite · Postgres · Oracle · <b>Firebird</b>}}
    ENG --> DIA[Dialect + DdlRules]
    ENG --> INT[SchemaIntrospector]
    ENG --> FEAT[EngineFeature]
    ENG --> TM[type_mapping.rs<br/>LogicalType]
    CMD --> BK[DatabaseBackend]
    BK --> SQLX[sqlx<br/>MySQL · SQLite · PG]
    BK --> ORA[oracle/ · oracledb]
    BK --> FB[<b>firebird/ backend</b><br/>rsfbclient pure_rust<br/>sin fbclient]
    BK --> TUN[tunnel.rs → PHP]
    TUN -.fase 7.-> P5[<b>pyro_tunnel_fb.php · pdo_firebird</b>]
    FB --> DB[(Firebird 4 / 5)]
    style FB fill:#fde2c8,stroke:#e8590c
    style P5 fill:#fde2c8,stroke:#e8590c
```

| Pieza | Archivo | Para Firebird |
|---|---|---|
| Motor | `db/engine.rs` | Agregar `Firebird` (`"firebird"` en serde) |
| Ejecución | `db/backend.rs` | `firebird/backend.rs` sin sqlx, como `oracle/backend.rs` |
| Dialecto | `db/dialect.rs` | `FirebirdDialect`: comillas dobles, `UPDATE OR INSERT` / `MERGE`, `OFFSET … FETCH`, `ROWS 1` |
| Introspección | `db/introspect.rs` | `firebird/introspector.rs` sobre tablas `RDB$` |
| Tipos | `db/type_mapping.rs` | Un parse y un render de tipos Firebird |
| Funciones | `db/features.rs` | Lista nueva, creciendo por fases |
| Editor | `src/services/sqlDialect.ts`, `sqlFormat.ts` | SQL estándar con palabras clave de Firebird (CodeMirror y sql-formatter no tienen dialecto Firebird) |
| Separador | `restore.rs`, `sqlStatementExtractor.ts` | `firebird/sql.rs` y `firebirdStatements.ts` con `SET TERM` |
| DDL frontend | `src/services/ddl/` | `firebirdDdl.ts` |

## 3. Decisiones

### D1. Driver: `rsfbclient` 0.30.0 con `pure_rust` (decidido en la fase 0)

| | [rsfbclient](https://docs.rs/crate/rsfbclient/latest) (`pure_rust`) | [firebirust](https://docs.rs/crate/firebirust/latest) | [sqlx-firebirdsql](https://docs.rs/crate/sqlx-firebirdsql/latest) |
|---|---|---|---|
| fbclient | No | No | No (usa firebirust) |
| Async | No (iría en `spawn_blocking`) | Sí y no | Sí, sobre **sqlx-core 0.9** (PyroStudio usa 0.8) |
| Versión | 0.30.0 (30 nov 2026), muy activo | 0.6.4 | 0.1.0 |
| Cifrado del canal | Solo **Arc4** (ChaCha con el parche) | ChaCha64, ChaCha y Arc4 | Igual que firebirust |
| Resultado fase 0 | Pasa todo salvo los límites de abajo | Descartado | Descartado |

Ver la nota «Hecho» de la fase 0 para el detalle.

**Parche (DECIDIDO por Carlos, 2026-12-11):** los huecos se proponen al proyecto `rsfbclient` y, mientras se aceptan, PyroStudio usa el fork [`cgarciagl/rsfbclient`](https://github.com/cgarciagl/rsfbclient) con `[patch.crates-io]` fijado a un commit de la rama `pyrostudio-master` (ver `src-tauri/Cargo.toml`). Esa rama es `master` de rsfbclient más el PR que falta por integrar.

| Arreglo | PR | Estado (2026-12-15) |
|---|---|---|
| Un texto que no decodifica devuelve el error pero ya no rompe la conexión | [#250](https://github.com/fernandobatels/rsfbclient/pull/250) | Integrado en `master` |
| Cifrado ChaCha64 / ChaCha (elige el más fuerte que ofrece el servidor, como fbclient) | [#251](https://github.com/fernandobatels/rsfbclient/pull/251) | Aprobado, pendiente de integrar (incluido en `pyrostudio-master`) |
| Plan sin ejecutar: `statement_plan(sql, named_params) -> StmtPlan { plan, explained }` | [#243](https://github.com/fernandobatels/rsfbclient/pull/243) (de otro autor) | Integrado en `master`; nuestro #252 queda superado y se cierra en su favor |

PyroStudio ya usa solo la API de `master` (`StmtPlan`), así que cuando salga en crates.io una versión con #251 basta con quitar el `[patch.crates-io]` y fijar esa versión. La rama vieja `pyrostudio` (con `PlanFormat`) ya no se usa.

Los BLOB con subtipo propio no se proponen: los mantenedores los dejan sin soporte a propósito (hay una prueba que lo exige). PyroStudio los lee con `CAST(… AS BLOB SUB_TYPE BINARY)`.

### D2. Una conexión = una base de datos (sin esquemas)

Firebird no tiene esquemas (hasta Firebird 6): una base es un archivo (o un alias de `databases.conf`) y la conexión se hace a ella. El nivel «database» de PyroStudio muestra **un solo nodo** con el alias o el nombre del archivo, como SQLite.

```mermaid
flowchart LR
    C["Perfil: host, puerto 3050,<br/>usuario, <b>base = ruta o alias</b>"] --> D["EMPLOYEE (único nodo 'database')"]
    D --> T1[Tablas]
    D --> T2[Vistas]
    D --> T3[Procedimientos, funciones, paquetes]
    D --> T4[Generadores, excepciones, dominios]
```

- La base se elige en el perfil: ruta en el servidor (`/var/lib/firebird/data/x.fdb`, `C:\datos\x.fdb`) o alias.
- Cambiar de base = otro perfil o editar el perfil. No hay `USE`.
- `CREATE DATABASE` y `DROP DATABASE` no tienen sentido desde una conexión abierta a otra base: `DatabaseManagement` no aplica.

### D3. Versión mínima: Firebird 4.0, dialecto 3

- Se lee `rdb$get_context('SYSTEM','ENGINE_VERSION')` al conectar y se **rechaza** cualquier versión menor a 4.0 con un mensaje claro.
- Se lee `MON$DATABASE.MON$SQL_DIALECT` y se **rechaza** el dialecto 1 (ahí `DATE` es un timestamp y las comillas dobles son cadenas).
- 4.0 trae `INT128`, `DECFLOAT`, zonas horarias, `SET STATEMENT TIMEOUT`, identificadores de 63 caracteres y `RDB$` más completo. 5.0 suma índices parciales, el profiler y `SKIP LOCKED`.
- Si después alguien pide 3.0, se evalúa aparte (cambian tipos, timeout e identificadores).

### D4. Mayúsculas y comillas

Igual que Oracle (D4 de `ORACLE_PLAN.md`): los nombres sin comillas se guardan en MAYÚSCULAS, PyroStudio siempre cita lo que lee del catálogo, el diseñador propone MAYÚSCULAS con aviso y las transferencias usan `transfer::target_case`. Los nombres en `RDB$` vienen como `CHAR` con espacios a la derecha: siempre `TRIM`.

### D5. Charset: conexión en UTF8 y columnas heredadas

- La conexión siempre pide `UTF8`; el servidor translitera las columnas `WIN1252`, `ISO8859_1`, etc.
- Las columnas `CHARACTER SET NONE` (comunes en bases migradas) llegan como bytes crudos, y si no son UTF-8 válido **el driver falla y la conexión queda inservible** (fase 0). Por eso la rejilla y el introspector piden esas columnas como `CAST(col AS VARCHAR(n) CHARACTER SET OCTETS)` y las decodifican en Rust con un charset «para datos heredados» del perfil (por defecto `WIN1252`).
- En el editor de consultas, un error de decodificación se muestra como error de la consulta; con el parche (D1) la conexión sigue sirviendo.

### D6. Transacciones y DDL

- En Firebird todo corre dentro de una transacción. Se emula el autocommit como en Oracle: cada sentencia del editor hace commit al terminar; un script con `COMMIT`/`ROLLBACK` maneja la suya.
- El **DDL es transaccional** (un rollback deshace un `CREATE TABLE`), pero un objeto creado no se puede usar en la misma transacción hasta el commit (`Table unknown`, fase 0). El diseñador aplica el DDL en una transacción, hace commit, y solo después mueve datos.
- Solo lectura nativa: `SET TRANSACTION READ ONLY` (el servidor rechaza cualquier escritura).

### D7. Sin dataset Ragnos

> **Actualización (2026-12-22):** Ragnos ya soporta Firebird, así que «Generar dataset Ragnos» se habilitó también en este motor. Lo que sigue es la decisión original.

Ragnos (MariaDB/MySQL, PostgreSQL, SQLite y Oracle) no soporta Firebird, y CodeIgniter 4 no tiene driver oficial. «Generar dataset Ragnos» se **oculta** para Firebird. Si Ragnos agrega Firebird después, se suma un mapeo como el de Oracle (fase 4 de `ORACLE_PLAN.md`); el formato de la spec lo decide Carlos.

### D8. Túnel PHP con `pdo_firebird`

`interbase` (`ibase_*`) salió del núcleo de PHP en 7.4; `pdo_firebird` sigue incluida y en PHP 8.4 entiende los tipos de Firebird 4. Las dos necesitan `fbclient` en el servidor web. El túnel usa `pdo_firebird`; con PHP < 8.4 la sesión pide `SET BIND OF INT128 TO VARCHAR`, `SET BIND OF DECFLOAT TO VARCHAR` y `SET BIND OF TIME ZONE TO LEGACY`. Puerto por defecto `['3050']`.

## 4. Fases

```mermaid
flowchart LR
    F0[F0 Prueba del driver ✓] --> F1[F1 Conexión y editor]
    F1 --> F2[F2 Explorador, rejilla y tipos]
    F2 --> F3[F3 Edición y diseñador]
    F3 --> F4[F4 ER, IA y EXPLAIN]
    F4 --> BETA{{Firebird beta}}
    BETA --> F5[F5 Volcado y transferencia]
    BETA --> F6[F6 Herramientas de servidor]
    F5 --> F7[F7 Túnel PHP pdo_firebird]
    F6 --> F8[F8 Pulido y fin de la beta]
    F7 --> F8
    style F0 fill:#d3f9d8,stroke:#2b8a3e
    style BETA fill:#d3f9d8,stroke:#2b8a3e
```

| Fase | Frente a Oracle | Por qué |
|---|---|---|
| F0 Driver | igual | Un candidato claro; quedan huecos del driver |
| F1 Conexión y editor | menor | Pool, autocommit, cancelar y separador ya tienen molde |
| F2 Explorador y tipos | igual | `RDB$` usa códigos numéricos; sin `GET_DDL` |
| F3 Diseñador | igual | Dominios, generador + trigger, `ALTER COLUMN TYPE` limitado |
| F4 ER, IA, EXPLAIN | menor | Sin Ragnos; el plan depende del driver |
| F5 Volcado y transferencia | **mayor** | DDL a mano, BLOB grandes en scripts |
| F6 Servidor | menor | `MON$` cubre menos pantallas |
| F7 Túnel | igual | `pdo_firebird` en vez de `oci8` |
| F8 Pulido y E2E | igual | Demo Docker con la base `employee` |

### Fase 0. Prueba corta del driver · riesgo alto (decide todo lo demás)

Un ejemplo aislado en `spikes/firebird-driver/` contra `firebirdsql/firebird:4` y `:5` con la configuración por defecto (`WireCrypt = Required`, `Srp256`):

- [x] Conectar con usuario normal, Srp256 y canal cifrado (WireCrypt obligatorio del servidor).
- [x] Leer **cualquier tipo como texto**: `SMALLINT` a `INT128`, `NUMERIC(18,4)` y `NUMERIC(38,6)`, `DECFLOAT(16/34)`, `FLOAT`, `DOUBLE`, `DATE`, `TIME`, `TIMESTAMP`, `TIME/TIMESTAMP WITH TIME ZONE`, `CHAR`, `VARCHAR` con emoji, `OCTETS`, `BOOLEAN`, BLOB de texto y binario (2 MB ida y vuelta).
- [x] Leer filas en streaming sin cargar todo en memoria.
- [x] Paginación con `OFFSET … FETCH`.
- [x] Errores con código, GDS, SQLSTATE y posición; la conexión sigue viva.
- [x] PSQL: procedimiento con `;` dentro, procedimiento seleccionable, `EXECUTE BLOCK`, excepción propia con contexto.
- [x] Transacciones: rollback de datos y de DDL.
- [x] `RDB$DB_KEY` como localizador de fila.
- [x] Catálogo `RDB$`: columnas de todas las tablas.
- [x] Cancelar una consulta larga sin cerrar la conexión, y `SET STATEMENT TIMEOUT`.
- [x] Varias conexiones a la vez en hilos distintos.
- [x] Base heredada `WIN1252` con una columna `CHARACTER SET NONE`.
- [x] Compila sin dependencias de sistema en Windows, Linux y macOS: `.github/workflows/firebird-spike.yml` (también corre la prueba contra Firebird 4 y 5).
- [x] **Decisión D1** anotada aquí con lo que faltó en cada crate.

> **Hecho (fase 0, 2026-12-11). Decisión D1: `rsfbclient` 0.30.0 con `pure_rust`, versión fijada con `=`.** Probado contra Firebird 5.0.4 y 4.0.7 en Docker con la configuración por defecto (local y CI); compila en Windows, macOS y Linux sin fbclient ni dependencias de C ([ejecución](https://github.com/cgarciagl/PyroStudio/actions/runs/48861035847)).
>
> **rsfbclient: lo que pasa.**
> - Conecta con `Srp256` y canal cifrado (`MON$WIRE_ENCRYPTED = true`, plugin `Arc4`) en 20 a 60 ms.
> - Tipos: todos llegan bien. `INT128` y `NUMERIC(38,6)` exactos, `DECFLOAT` y los tipos con zona horaria llegan como texto (`13:45:10.0000 America/Mexico_City`, `2026-12-11 13:45:10.0000 -06:00`), BLOB de texto como texto y binarios como bytes. `Column.raw_type` da el tipo original.
> - Streaming: 200 000 filas en 0,27 a 0,35 s, la primera a los 2 ms (`query_iter`).
> - Errores: `sqlcode`, códigos GDS, SQLSTATE y **posición** (`line 1, column 8`); la conexión sigue viva. Las excepciones de PSQL traen el contexto (`At block line: 1, col: 24`).
> - Cancelar: `statement_cancel_handle().request()` (`op_cancel`) corta con `HY008` y la conexión sigue viva, sin privilegios. `SET STATEMENT TIMEOUT` también.
> - Transacciones explícitas, rollback de DDL, `RDB$DB_KEY` (8 bytes) en `WHERE`, catálogo de 534 columnas en 5 ms. `SimpleConnection` es `Send`: va en `spawn_blocking`.
>
> **rsfbclient: lo que falta.**
> - **Cifrado solo Arc4.** Si el servidor quita `Arc4` de `WireCryptPlugin` (solo ChaCha), la conexión se rechaza. La configuración por defecto de 4 y 5 incluye Arc4. *Resuelto con el parche: conecta con ChaCha64 por defecto, y con servidores solo ChaCha o solo Arc4.*
> - **Sin plan de ejecución:** no expone `isc_info_sql_get_plan` ni `isc_info_sql_explain_plan`. *Resuelto con el parche (`statement_plan`).*
> - **Un error al decodificar texto rompe la conexión:** una columna `NONE` con bytes que no son UTF-8 falla y la siguiente consulta da `Connection rejected`. *Resuelto con el parche: el error se informa y la conexión sigue.* D5 sigue haciendo falta para mostrar esos datos.
> - **BLOB con subtipo distinto de 0 y 1** (BLR, ACL o subtipos propios) falla al preparar la consulta; con `CAST(col AS BLOB SUB_TYPE BINARY)` funciona. La rejilla lo hace para esas columnas.
> - `DATE` y `TIME` llegan como timestamp (`2026-12-11 00:00:00`); la rejilla los formatea según `raw_type` (570 y 560).
> - No trae la API de servicios en `pure_rust` (gbak, estadísticas): queda fuera de PyroStudio.
>
> **firebirust 0.6.4, descartado.** Trae todo el resultado a memoria antes de la primera fila (sin streaming), no tiene getter para `INT128` (`Number exceeds maximum value`) y, tras ese error, la conexión queda rota (`Authentication error` en cada consulta). Su punto fuerte es ChaCha.
>
> **sqlx-firebirdsql 0.1.0, descartado.** Está hecho sobre firebirust (mismos límites) y sobre sqlx-core 0.9, mientras PyroStudio usa sqlx 0.8.

### Fase 1. Conexión y editor de consultas · riesgo medio

- [x] `DbEngine::Firebird`, `FirebirdDialect`, `firebird/{mod,connect,backend,row,sql,introspector}.rs`. SSH igual que los demás (es TCP).
- [x] Pool propio como el de Oracle (descartar la conexión tras un error de E/S o de decodificación), cada llamada en `spawn_blocking`.
- [x] `ConnectionModal` / `useConnectionForm.ts`: motor Firebird, puerto 3050, base = ruta o alias, rol opcional y charset de datos heredados (D5).
- [x] `capabilities.rs`: versión con `rdb$get_context`, rechazo de < 4.0 y de dialecto 1 (D3).
- [x] Ejecución, scripts, streaming, autocommit emulado (D6) y cancelación con `statement_cancel_handle`.
- [x] Paginación de la rejilla con `OFFSET n ROWS FETCH NEXT m ROWS ONLY` (`Dialect::page_clause`).
- [x] Editor: palabras clave de Firebird en CodeMirror, formateador `sql`, consulta inicial sobre `RDB$RELATIONS`. `RDB$DATABASE` hace de `dual`.
- [x] **Separador de sentencias** (`firebird/sql.rs` y `src/services/firebirdStatements.ts`): `SET TERM ^ ;` cambia el terminador (comando de isql, no llega al servidor); `CREATE PROCEDURE/FUNCTION/TRIGGER/PACKAGE` y `EXECUTE BLOCK` llevan `;` dentro. Más comentarios, cadenas `'…'`, `q'{…}'` y comillas dobles. Las mismas pruebas en Rust y TS.
- [x] `safe_mode.rs` / `read_only.rs`: reconocer `EXECUTE BLOCK`, `EXECUTE PROCEDURE`, `UPDATE OR INSERT`, `MERGE`, `RECREATE`, `CREATE OR ALTER`, `ALTER SEQUENCE`, `SET GENERATOR`. Solo lectura con `SET TRANSACTION READ ONLY` (D6).

> **Hecho (fase 1, commit `34befd3`).** Probado contra Firebird 5.0 y 4.0 en Docker (12/12 pruebas `db::firebird`, 645/645 unitarias Rust, `pnpm test` y `pnpm run build` en verde). Pool propio con `clear_statement_cache()` al devolver conexiones al pool y antes de DDL para evitar bloqueos de metadatos. Pendientes: introspección completa `RDB$` y tipos en rejilla (fase 2).

### Fase 2. Explorador, rejilla y tipos · riesgo medio

- [x] `firebird/introspector.rs` sobre `RDB$RELATIONS`, `RDB$RELATION_FIELDS` + `RDB$FIELDS` (tipo por código, subtipo, escala, charset), `RDB$RELATION_CONSTRAINTS`, `RDB$REF_CONSTRAINTS`, `RDB$INDICES` + `RDB$INDEX_SEGMENTS`, `RDB$TRIGGERS`, `RDB$GENERATORS`, `RDB$PROCEDURES`, `RDB$FUNCTIONS`, `RDB$PACKAGES`, `RDB$EXCEPTIONS`; dominios con nombre (no los `RDB$nnn` automáticos); autocompletado. Siempre `TRIM` y sin objetos de sistema (`RDB$SYSTEM_FLAG = 1`).
- [x] `table_storage`: DDL de la tabla generado a mano desde el catálogo (no hay `GET_DDL`); lo reutiliza la fase 5.
- [x] Rejilla y `CellInspectorDrawer`:

| Tipo Firebird | Se muestra | Edición |
|---|---|---|
| `SMALLINT`, `INTEGER`, `BIGINT` | número | número |
| `INT128`, `NUMERIC(p,s)`, `DECIMAL(p,s)` | texto exacto | texto |
| `DECFLOAT(16/34)` | texto | texto |
| `FLOAT`, `DOUBLE PRECISION` | número | número |
| `DATE`, `TIME`, `TIMESTAMP` | fecha, hora, fecha y hora (según `raw_type`) | igual |
| `TIME/TIMESTAMP WITH TIME ZONE` | texto con zona | texto |
| `CHAR`, `VARCHAR` | texto (`CHAR` sin espacios finales al editar) | texto |
| `CHAR/VARCHAR … OCTETS` | hex | hex |
| `BOOLEAN` | booleano | casilla |
| `BLOB SUB_TYPE TEXT` | texto | inspector de texto |
| `BLOB SUB_TYPE BINARY` y otros subtipos | hex (otros con `CAST`) | igual que BLOB |
| `ARRAY` | texto, solo lectura | — |
| Columnas `COMPUTED BY` | según su tipo, solo lectura | — |

- [x] Filas sin PK: `UPDATE`/`DELETE … WHERE <fila completa> ROWS 1` (Firebird acepta `ROWS n` en `UPDATE` y `DELETE`, equivale a `LIMIT 1`). `RDB$DB_KEY` solo es estable dentro de una transacción, así que no se usa como llave entre lecturas.
- [x] `src/utils/columnTypes.ts`: clasificar los tipos de Firebird.

> **Hecho (fase 2, commit `4b8a377`).** Probado contra Firebird 5.0 y 4.0 en Docker (15/15 pruebas `db::firebird`, incluyendo base heredada `WIN1252` con columna `CHARACTER SET NONE` decodificada vía `browse_select_list`, índices por expresión, triggers, FKs, síntesis manual de DDL y edición `ROWS 1` en tablas sin PK; 127/127 archivos Vitest). Pendientes: edición con `RETURNING`, diseñador de tablas y gestor de índices (fase 3).

### Fase 3. Edición de datos y diseño de tablas · riesgo alto

- [x] `update_cell` / `delete_row` / `EditRecordModal` con `RETURNING` (Firebird lo soporta en `INSERT`, `UPDATE` y `DELETE`). (2026-12-15: no hace falta `RETURNING`. La edición usa la llave o `RDB$DB_KEY` con `ROWS 1` y deshace si no cambia exactamente una fila, igual que los demás motores; ninguno usa `RETURNING`.)
- [x] `DdlRules` de Firebird: `ALTER TABLE … ALTER COLUMN x TYPE …`, `SET DEFAULT` / `DROP DEFAULT`, `SET NOT NULL` / `DROP NOT NULL`, `ALTER COLUMN x TO y` (renombrar), `ALTER COLUMN x POSITION n` (sí hay posición de columna), `ADD` / `DROP`, **DDL transaccional** con commit antes de mover datos (D6).
- [x] `schema_design.rs` / `column_change.rs`: identity (`GENERATED BY DEFAULT AS IDENTITY`), `DEFAULT`, `NOT NULL`, `COMMENT ON`, PK/FK/UK con `ON UPDATE` y `ON DELETE`, `CHECK`. Convertir una columna existente en identity no se puede: se rechaza con mensaje claro, como en Oracle.
- [x] Autoincremento heredado: una columna llenada por un trigger `BEFORE INSERT` con `GEN_ID`/`NEXT VALUE FOR` se muestra como autoincremento de solo lectura en el diseñador (y Ragnos/IA la ven así).
- [x] Columnas basadas en dominio: se muestran con el dominio; cambiar el tipo de un dominio queda fuera del diseñador. (Estructura: `DOMAIN X` en «extra»; el DDL usa el dominio. Prueba `phase3_domains_and_refused_type_changes`.)
- [x] `ALTER COLUMN TYPE` solo permite cambios compatibles (agrandar, no achicar ni cambiar de familia): el diseñador lo avisa antes y, si hace falta, propone columna nueva + copia + renombre. (`firebird_type_change_refusal`: BLOB, texto a no-texto, texto más corto y entero de menor almacenamiento, comprobado en FB 4 y 5; el mensaje trae los pasos con `CAST`.)
- [x] `type_mapping.rs`: parse y render de tipos Firebird.
- [x] `src/services/ddl/firebirdDdl.ts` y presets (id `BIGINT` identity, `VARCHAR(255)`, `NUMERIC(18,2)`, `TIMESTAMP`, `BLOB SUB_TYPE TEXT`, `BOOLEAN`).
- [x] Gestor de índices: `ASC`/`DESC`, `UNIQUE`, por expresión (`COMPUTED BY`) y parciales (`WHERE`, Firebird 5).
- [x] Renombrar tablas: Firebird no tiene `RENAME TABLE`; se ofrece solo si la tabla no tiene dependencias, creando la nueva y copiando, o se deshabilita con explicación. Borrar con `DROP TABLE`. (Se deshabilita con explicación en el menú contextual; el diseñador da el mismo mensaje: duplicar con el nombre nuevo y borrar la original.)

> **Hecho parcial (fase 3, commit `a74c061`).** Diseñador (`schema_design.rs`: `ALTER COLUMN … TO`, `TYPE` sin `USING`, `DROP IDENTITY`, PK `PK_<tabla>`, rechazo de identity en columna existente, nombres en MAYÚSCULAS), presets, gestor de índices (`DESC`, `UNIQUE DESC`, `COMPUTED BY`, comentario) y duplicar tabla; 16/16 pruebas `db::firebird` en FB 5 y FB 4, 650 pruebas Rust, 729 Vitest. **Pendientes:** `RETURNING` en edición, autoincremento heredado por trigger en el diseñador, dominios en el diseñador, aviso de `ALTER TYPE` incompatible, índices parciales (FB 5), renombrar tabla (sin `RENAME TABLE`), `ALTER COLUMN POSITION`.

### Fase 4. Diagrama ER, IA y EXPLAIN · riesgo medio → **Firebird beta**

- [x] Diagrama ER: usa el introspector común; Firebird no tiene esquemas, por lo que el diagrama corresponde a la única base de la conexión.
- [x] IA: prompt específico de Firebird con `FIRST`/`SKIP` u `OFFSET … FETCH`, `RDB$DATABASE`, nombres en mayúsculas y reglas PSQL de solo lectura.
- [x] `EXPLAIN`: obtiene el plan clásico (`StmtPlan.plan`) y el detallado (`StmtPlan.explained`) con una sola llamada a `statement_plan` al preparar la sentencia; no ejecuta la consulta ni ofrece `ANALYZE`.
- [x] «Generar dataset Ragnos» oculto para Firebird; habilitado el 2026-12-22 (ver D7).
- [x] README en español e inglés actualizado con «Firebird (beta)» y sus límites.

**Con las fases 0 a 4 hay una «Firebird beta».** La versión, el tag y la release los hace Carlos.

### Fase 5. Backup, restauración y transferencia · riesgo alto

**Decisión de alcance (Carlos, 2026-12-14):** no reconstruir un sistema de backup SQL portable para Firebird. El backup/restauración nativo se resolverá con `gbak`; las transferencias entre motores usarán parámetros binarios nativos. La feature `SqlDump` permanecerá deshabilitada para Firebird. No se habilitará hasta que exista una necesidad concreta y una restauración portable validada.

- [x] Respaldo y restauración nativos con `gbak` (`firebird/gbak.rs`, 2026-12-15): detección (PATH, `FIREBIRD_HOME`/`FIREBIRD`, rutas Windows/macOS/Linux, banner `gbak -z`) o ruta elegida por el usuario; modo cliente (`.fbk` en este equipo, se escribe a un temporal y se renombra al terminar) y modo service (`-se host/port:service_mgr`, archivo en el disco del servidor); credenciales por `ISC_USER`/`ISC_PASSWORD` (nunca en la línea de comandos); progreso con `-verbint` (evento `firebird-gbak-progress`), cancelación (mata el proceso y borra el temporal) y errores `ERROR:` de gbak. Restaurar crea la base (`-c`) o reemplaza con `-rep` tras confirmación; nunca sobre la base abierta ni en conexiones de solo lectura. UI propia en el modal de respaldo (`FirebirdGbakPanel`). Prueba `phase5_gbak_backup_and_restore_roundtrip` con `PYRO_TEST_GBAK` (en CI se copia gbak del contenedor de Firebird 4/5).
- [x] Transferencia de BLOB binario y texto Firebird ↔ SQLite con parámetros binarios nativos cuando el destino es Firebird (SQLite recibe literales `X'…'`: su pool tiene una sola conexión y una transacción aparte se bloquea contra la sesión dedicada que desactiva las FK); preserva bytes, BLOB vacío y NULL, con verificación posterior en ambos sentidos y pruebas contra Firebird 4/5.
- [x] Inserción Firebird por lotes transaccionales: un commit por chunk y rollback del chunk ante error; INSERT parametrizado por fila.
- [x] Firebird como origen mediante cursor nativo y canal acotado; conserva `serde_json::Value` y no materializa el conjunto completo.
- [x] Límite estimado de 16 MiB por lote de lectura Firebird, además del máximo de filas configurado. El canal del productor tiene capacidad de una fila para aplicar backpressure. Una fila individual que supere el presupuesto se procesa sola en un lote excepcional; no se divide el BLOB porque el driver entrega la fila ya materializada. Por tanto, 16 MiB es un presupuesto por lote, no un límite absoluto de memoria del proceso.
- [x] Transferencia Firebird ↔ MariaDB/MySQL ↔ PostgreSQL ↔ SQLite ↔ Oracle: revisar y completar mapeos `LogicalType`, `target_case`, BLOB, identidad/secuencias y verificación por motor. (6032961: `IF [NOT] EXISTS` se traduce a `EXECUTE BLOCK`; prueba `phase5_transfer_matrix_roundtrips_through_other_engines`, en CI con SQLite/PG 17/MariaDB 11 y Oracle si hay `PYRO_TEST_ORACLE_URL`.)
- [x] Validar sincronización de generadores/identity con pruebas de ida y vuelta contra Firebird 4 y 5. (`FirebirdDialect::sync_sequence` con `RESTART WITH MAX+1`; cubierto por la matriz.)
- [x] Verificar importación/exportación Excel en Firebird y añadir pruebas específicas donde falten. (1e09e59: booleanos, `UPDATE OR INSERT … MATCHING` / `MERGE` para los modos con llave, paginación del exportador con el dialecto; prueba `phase5_excel_import_and_export`.)
- [x] Pruebas adicionales de memoria/cancelación/errores para transferencias Firebird, incluidos BLOB grandes, NULL y BLOB vacío. (Memoria y BLOB: pruebas del presupuesto por lote y de SQLite ↔ Firebird. Errores: `phase5_transfer_errors_roll_back_the_chunk_and_keep_the_connection`, con PK duplicada y valor demasiado largo; solo se deshace el lote que falla y la conexión sigue viva. Cancelación: las transferencias no se pueden cancelar en ningún motor, así que no aplica.)
- [x] `SqlDump` deliberadamente deshabilitado para Firebird. No añadir un exportador SQL parcial al flujo público.

**Fuera de alcance por decisión actual:** literales BLOB reconstruidos con `BLOB_APPEND`, bloques `EXECUTE BLOCK` para cargas masivas y restauración SQL portable. El volcado SQL experimental (`firebird/dump.rs` y `data.rs`) se borró el 2026-12-15 (DECIDIDO por Carlos); queda en el historial de git. Los BLOB entre motores se transfieren mediante parámetros binarios; no se convierten a SQL hexadecimal para el destino Firebird.

**Estado (2026-12-15):** hechos gbak, la matriz de transferencia con las cinco bases (identity incluida) y Excel. Fase 5 completa. DECIDIDO por Carlos (2026-12-15): `BIGINT UNSIGNED` de MariaDB/MySQL se transfiere como `BIGINT` (`INTEGER` en SQLite) conservando el autoincremento; un valor mayor a 2^63-1 hace fallar el INSERT. Oracle sigue con `NUMBER(20,0)`. SQLite como destino usa literales (su pool de una conexión se bloquea con una transacción aparte).

### Fase 6. Herramientas de servidor · riesgo medio (depende de permisos)

Las tablas `MON$` muestran a un usuario normal solo sus propias conexiones; `SYSDBA`, el dueño de la base o el rol `RDB$ADMIN` (o el privilegio `MONITOR_ANY_ATTACHMENT`) ven todo. Se detecta al conectar, como en Oracle.

| EngineFeature | En Firebird | Permiso |
|---|---|---|
| ProcessList | `MON$ATTACHMENTS` + `MON$STATEMENTS`; cancelar con `DELETE FROM MON$STATEMENTS`, desconectar con `DELETE FROM MON$ATTACHMENTS` | propias o admin |
| Dashboard / HealthMonitor | `MON$DATABASE` (página, tamaño, **brecha OIT/OAT/OST** y sweep), `MON$IO_STATS`, `MON$MEMORY_USAGE`, `MON$RECORD_STATS` | admin para todo |
| SlowQueryAnalyzer | solo las sentencias activas (`MON$STATEMENTS`); no hay historial sin la API de trace | admin |
| LocksInspector | transacciones activas y antiguas (`MON$TRANSACTIONS`); Firebird no expone la tabla de bloqueos por SQL | admin |
| Routines | procedimientos, funciones, **paquetes**, triggers de tabla, de base y de DDL | ninguno |
| Sequences | generadores (sin los de identity) | ninguno |
| Users | `SEC$USERS`, roles, `GRANT` de objetos y privilegios de sistema | admin |
| TableMaintenance | `SET STATISTICS INDEX`, `ALTER INDEX … INACTIVE/ACTIVE` (reconstruir) | dueño |
| AnalyzeExecution | estadísticas de la sentencia desde `MON$RECORD_STATS`/`MON$IO_STATS` de la propia conexión, o el profiler de Firebird 5 (`RDB$PROFILER`) | ninguno / admin |
| No aplican | `DatabaseManagement` (D2), `Partitions`, `Events` (salvo `POST_EVENT`), `StorageEngines`, binlog, sweep (sin API de servicios) | — |

- [x] Detección de permisos al conectar y lista de features dinámica: `Users` solo aparece con SYSDBA o `ADMIN ROLE` (`firebird::users::can_manage_users`). Procesos, bloqueos, panel y salud se activan siempre: un usuario normal ve solo sus conexiones y un aviso lo dice.
- [x] Cada fila de la tabla anterior, activada en `features.rs` cuando esté lista: ProcessList, Dashboard, HealthMonitor, SlowQueryAnalyzer, LocksInspector, Routines, Sequences, Users y TableMaintenance (`firebird/{monitor,routines,sequences,users}.rs`; pruebas `phase6_*` en FB 4 y 5). Usuarios: privilegios DDL y `ADMIN ROLE` en el ámbito global, `SELECT/INSERT/UPDATE/DELETE/REFERENCES` por tabla, roles; los de columna, `EXECUTE` y `USAGE` se muestran sin editar; borrar un usuario hace antes `REVOKE ALL ON ALL` (DROP USER deja los permisos en la base).
- [ ] AnalyzeExecution (opcional): pendiente.

### Fase 7. Túnel PHP con `pdo_firebird` · riesgo medio

- [x] `tunnel/pyro_tunnel_fb.php` (nombre que ya usaba el formulario de conexión) con `pdo_firebird`, las mismas funciones de seguridad que `pyro_tunnel.php` (verificadas por `tunnel/tests/tunnel_fb_test.php`) y el mismo formato de respuesta. `db` = ruta o alias de la base (sin `;`), `role` opcional.
- [x] `PYRO_DEFAULT_ALLOWED_DB_PORTS = ['3050']`; otros con `PYRO_TUNNEL_ALLOWED_DB_PORTS` o `$allowedDbPorts`. `PYRO_TUNNEL_DB_TLS=required` se rechaza con 217: Firebird cifra con WireCrypt, no TLS.
- [x] `SET BIND` siempre (no solo PHP < 8.4, porque también depende de la versión de fbclient): INT128, NUMERIC(38), DECFLOAT, zonas horarias, fechas y horas a texto (las fracciones se conservan). Transacciones siempre explícitas: pdo_firebird de PHP 8.3 confirma cada sentencia aunque se llame `beginTransaction()`, así que el script apaga el autocommit y confirma él mismo cada sentencia que sale bien; con `COMMIT`/`ROLLBACK` en el lote, lo no confirmado se revierte al final; `readOnly=1` nunca confirma. Diferencias conocidas frente a la conexión directa: los DOUBLE llegan como texto y las fracciones de segundo traen 4 dígitos.
- [x] `tunnel.rs` (puerto 3050, ruta de la base, rol, solo lectura, cancelación con `DELETE FROM MON$STATEMENTS`, nombre de la base y celdas decodificadas como en la conexión directa: booleanos, binarios, alias hex y charset heredado), `tunnel_script.rs`, `SaveTunnelScriptModal` y botón en Preferencias. Prueba `firebird_tunnel_backend_satisfies_contract` (contrato del backend + mismos valores que la conexión directa, FB 4 y 5) en el workflow de Firebird.
- [x] Mensaje claro si falta `pdo_firebird` o `fbclient` (error 203), antes de cualquier otra cosa.
- [x] Copiar el script idéntico a `cgarciagl/Tunel-For-Python` y revisar que los cinco scripts sigan iguales (Tunel-For-Python 1072bb1: los cinco idénticos; el cliente Python ganó `db_type="firebird"`).

### Fase 8. Pulido y fin de la beta · riesgo bajo

- [x] `advisor.rs`, `masking.rs`, `test_data.rs`, `diff.rs`, `migration.rs` con sintaxis Firebird. Prueba con servidor real `phase8_schema_diff_migration_applies_cleanly` (dos bases nuevas como SYSDBA): sin `BEGIN` (usa `SET TRANSACTION`), `RESTRICT` → `NO ACTION`, sin duplicar los índices que Firebird crea para cada llave foránea, aviso cuando una columna cambia de identidad.
- [x] Demo con Docker en `docs/demo/firebird/` (`firebirdsql/firebird:5` con una tienda pequeña, `init.sql`; la imagen ya no trae la base `employee`), y capturas de la app real en es/en.
- [x] Pruebas E2E con el binario Tauri (`scripts/e2e/firebird-e2e.mjs`, tauri-driver + Xvfb), como Oracle.
- [x] Job `firebird-integration` en `ci.yml` con Firebird 4 y 5; borrado `spikes/firebird-driver` y `firebird-spike.yml`.
- [x] Quitar «beta» del README en español e inglés.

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
    Huecos del driver: [0.4, 0.5]
    Charset NONE: [0.65, 0.6]
    Separador SET TERM: [0.7, 0.65]
    Servidor sin Arc4: [0.1, 0.2]
    Volcado de BLOB grandes: [0.55, 0.5]
    Permisos MON: [0.75, 0.35]
    Regresiones otros motores: [0.3, 0.85]
    Hosting sin pdo_firebird: [0.8, 0.3]
```

1. **Huecos del driver.** Cerrados con el parche del fork (D1) mientras se aceptan los PR; el riesgo es que los mantenedores pidan cambios o tarden. Mitigación: aislar el crate detrás de `firebird/backend.rs` y fijar el commit.
2. **Charset `NONE` en bases heredadas.** Mitigación: D5 y pruebas con una base `WIN1252` (ya en el spike).
3. **Separador con `SET TERM`.** Mitigación: pruebas en Rust y TS con procedimientos, triggers, paquetes y `EXECUTE BLOCK` reales.
4. **Servidor sin Arc4.** Resuelto con ChaCha en el parche.
5. **Regresiones en los otros motores.** Mitigación: todo detrás de `DbEngine::Firebird` y CI con los cinco motores.
6. **Hosting sin `pdo_firebird`.** Casi ningún hosting compartido lo trae: el script lo detecta y lo dice.

## 6. Cómo se prueba

- Local y CI: `docker run -d -p 3050:3050 -e FIREBIRD_ROOT_PASSWORD=masterkey -e FIREBIRD_USER=pyro -e FIREBIRD_PASSWORD=PyroPass1 -e FIREBIRD_DATABASE=pyro.fdb firebirdsql/firebird:5` (y `:4`) con `PYRO_TEST_FB_*` (ver `spikes/firebird-driver/README.md`).
- Base heredada `WIN1252` con columna `NONE`: `spikes/firebird-driver/setup.sql`.
- Esquema de ejemplo: `employee` (viene con Firebird) para el árbol, el ER y el demo.
- Pruebas de ida y vuelta: crear tabla → leer DDL → recrear → comparar; volcado → restaurar → comparar datos.
