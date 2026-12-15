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
    TUN -.fase 7.-> P5[<b>pyro_tunnel_firebird.php · pdo_firebird</b>]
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

**Parche (DECIDIDO por Carlos, 2026-12-11):** los huecos se proponen al proyecto `rsfbclient` y, mientras se aceptan, PyroStudio usa el fork [`cgarciagl/rsfbclient`](https://github.com/cgarciagl/rsfbclient) con `[patch.crates-io]` fijado a un commit de la rama `pyrostudio` (ver `spikes/firebird-driver/Cargo.toml`). La rama parte de `master` de rsfbclient (posterior a 0.30.0) y junta tres ramas, una por PR:

| Rama del fork | Arreglo |
|---|---|
| `fix/decode-error-keeps-connection` | Un texto que no decodifica devuelve el error pero ya no rompe la conexión |
| `feat/chacha-wire-crypt` | Cifrado ChaCha64 / ChaCha (elige el más fuerte que ofrece el servidor, como fbclient) |
| `feat/statement-plan` | `statement_plan(sql, PlanFormat::Brief / Detailed)`: plan sin ejecutar |

Los BLOB con subtipo propio no se proponen: los mantenedores los dejan sin soporte a propósito (hay una prueba que lo exige). PyroStudio los lee con `CAST(… AS BLOB SUB_TYPE BINARY)`. Cuando los PR se publiquen en crates.io, se quita el `[patch]` y se fija la versión nueva.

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

- [ ] `update_cell` / `delete_row` / `EditRecordModal` con `RETURNING` (Firebird lo soporta en `INSERT`, `UPDATE` y `DELETE`).
- [x] `DdlRules` de Firebird: `ALTER TABLE … ALTER COLUMN x TYPE …`, `SET DEFAULT` / `DROP DEFAULT`, `SET NOT NULL` / `DROP NOT NULL`, `ALTER COLUMN x TO y` (renombrar), `ALTER COLUMN x POSITION n` (sí hay posición de columna), `ADD` / `DROP`, **DDL transaccional** con commit antes de mover datos (D6).
- [x] `schema_design.rs` / `column_change.rs`: identity (`GENERATED BY DEFAULT AS IDENTITY`), `DEFAULT`, `NOT NULL`, `COMMENT ON`, PK/FK/UK con `ON UPDATE` y `ON DELETE`, `CHECK`. Convertir una columna existente en identity no se puede: se rechaza con mensaje claro, como en Oracle.
- [x] Autoincremento heredado: una columna llenada por un trigger `BEFORE INSERT` con `GEN_ID`/`NEXT VALUE FOR` se muestra como autoincremento de solo lectura en el diseñador (y Ragnos/IA la ven así).
- [ ] Columnas basadas en dominio: se muestran con el dominio; cambiar el tipo de un dominio queda fuera del diseñador.
- [ ] `ALTER COLUMN TYPE` solo permite cambios compatibles (agrandar, no achicar ni cambiar de familia): el diseñador lo avisa antes y, si hace falta, propone columna nueva + copia + renombre.
- [x] `type_mapping.rs`: parse y render de tipos Firebird.
- [x] `src/services/ddl/firebirdDdl.ts` y presets (id `BIGINT` identity, `VARCHAR(255)`, `NUMERIC(18,2)`, `TIMESTAMP`, `BLOB SUB_TYPE TEXT`, `BOOLEAN`).
- [x] Gestor de índices: `ASC`/`DESC`, `UNIQUE`, por expresión (`COMPUTED BY`) y parciales (`WHERE`, Firebird 5).
- [ ] Renombrar tablas: Firebird no tiene `RENAME TABLE`; se ofrece solo si la tabla no tiene dependencias, creando la nueva y copiando, o se deshabilita con explicación. Borrar con `DROP TABLE`.

> **Hecho parcial (fase 3, commit `a74c061`).** Diseñador (`schema_design.rs`: `ALTER COLUMN … TO`, `TYPE` sin `USING`, `DROP IDENTITY`, PK `PK_<tabla>`, rechazo de identity en columna existente, nombres en MAYÚSCULAS), presets, gestor de índices (`DESC`, `UNIQUE DESC`, `COMPUTED BY`, comentario) y duplicar tabla; 16/16 pruebas `db::firebird` en FB 5 y FB 4, 650 pruebas Rust, 729 Vitest. **Pendientes:** `RETURNING` en edición, autoincremento heredado por trigger en el diseñador, dominios en el diseñador, aviso de `ALTER TYPE` incompatible, índices parciales (FB 5), renombrar tabla (sin `RENAME TABLE`), `ALTER COLUMN POSITION`.

### Fase 4. Diagrama ER, IA y EXPLAIN · riesgo medio → **Firebird beta**

- [x] Diagrama ER: usa el introspector común; Firebird no tiene esquemas, por lo que el diagrama corresponde a la única base de la conexión.
- [x] IA: prompt específico de Firebird con `FIRST`/`SKIP` u `OFFSET … FETCH`, `RDB$DATABASE`, nombres en mayúsculas y reglas PSQL de solo lectura.
- [x] `EXPLAIN`: obtiene `PlanFormat::Brief` y `PlanFormat::Detailed` mediante `statement_plan` al preparar la sentencia; no ejecuta la consulta ni ofrece `ANALYZE`.
- [x] «Generar dataset Ragnos» oculto para Firebird.
- [x] README en español e inglés actualizado con «Firebird (beta)» y sus límites.

**Con las fases 0 a 4 hay una «Firebird beta».** La versión, el tag y la release los hace Carlos.

### Fase 5. Volcado, restauración y transferencia · riesgo alto

- [ ] `firebird/dump.rs`: volcado SQL portable propio dentro de una transacción `SNAPSHOT READ ONLY` con: dominios → generadores → excepciones → tablas sin FKs → datos → índices → FKs → comentarios → vistas → funciones, procedimientos y paquetes (con `SET TERM`) → triggers → permisos opcionales. No se sustituye por `gbak`: el SQL portable permite filtros y transferencia entre motores.
- [x] Detección local inicial de `gbak` en `firebird/gbak.rs`: busca en `PATH`, variables `FIREBIRD_HOME`/`FIREBIRD` y rutas convencionales de Windows, macOS y Linux; verifica el banner con `gbak -z` (sin exigir código de salida cero, porque la utilidad imprime la versión y termina con error si faltan los nombres de entrada/salida). La detección no ejecuta backups ni incorpora `gbak` como dependencia distribuida.
- [ ] Evaluar backup/restauración nativos mediante el ejecutable local detectado. `gbak` es una utilidad cliente: puede conectarse al servidor remoto mediante el protocolo Firebird; usando el modo de servicio, el archivo de backup se crea/lee en el servidor. Esta capacidad será una operación distinta del SQL Dump y requerirá gestionar credenciales y rutas locales/remotas con claridad.
- [ ] Datos en lotes con `EXECUTE BLOCK`; BLOB grandes: un literal de texto o `x'…'` tiene un tope de 32 KB, así que los BLOB mayores van en trozos (`BLOB_APPEND` en Firebird 4.0.2+).
- [x] Volcado de generadores de usuario: preserva el valor siguiente de `NEXT VALUE FOR` y el incremento al crear la secuencia en el destino. Los generadores internos de identity se excluyen; su sincronización posterior a la carga sigue pendiente.
- [x] Identity ajustados después de insertar datos (`ALTER TABLE … ALTER COLUMN … RESTART WITH`), leyendo `RDB$GENERATOR_NAME` y `GEN_ID(..., 0)` desde la misma sesión snapshot; queda pendiente validar el round-trip contra Firebird 4/5.
- [ ] Restauración con el separador de la fase 1.
- [x] Transferencia de BLOB binario y texto Firebird ↔ SQLite con parámetros binarios, preservando bytes, valores vacíos y NULL; verificación posterior habilitada en ambos sentidos y probada contra Firebird 4/5.
- [x] Inserción Firebird por lotes transaccionales: un solo commit por chunk, con rollback del chunk ante error, evitando una transacción/commit por cada fila. Los INSERT siguen parametrizados individualmente para no depender de límites de sentencia multi-row.
- [x] Transferencia con Firebird como origen mediante cursor nativo y canal acotado; el consumidor acumula como máximo un lote de filas y conserva `serde_json::Value` sin convertirlo a celdas Excel. La ruta paginada existente se mantiene para los demás motores. Pendiente: presupuesto por bytes y política para un BLOB individual excepcionalmente grande.
- [ ] `transfer.rs` / `data_compare.rs`: Firebird ↔ MariaDB ↔ PostgreSQL ↔ SQLite ↔ Oracle con `LogicalType` y `target_case`.
- [ ] Excel: importar crea tablas con tipos Firebird, exportar igual que los demás.
- [ ] Feature `SqlDump` activa en Firebird.

> **Avance incremental (sin cerrar la fase):** `transfer::target_case` contempla el plegado de identificadores de Firebird; `INT128` se conserva como decimal de 38 dígitos y `DECFLOAT(16/34)` como texto para evitar pérdida de escala; `TIME WITH TIME ZONE` tiene un tipo lógico propio; la importación Excel crea tablas con tipos Firebird y limita la carga a un `INSERT` por sentencia; los flujos distinguen BLOB de texto y binarios, y la exportación Excel conserva las claves binarias en la paginación. La revisión del backend confirma que `INT128`/`NUMERIC` se serializan como cadenas exactas y que el driver entrega `DECFLOAT` como texto; hay pruebas de regresión para estos valores. Se eliminó la dependencia de `HEX_ENCODE` en transferencias y paginación binaria: esa función solo está disponible desde Firebird 4.0.6, por lo que no era válida para todo Firebird 4. `BLOB_APPEND` está disponible desde 4.0.2 y su semántica de subtipo debe contemplarse al reconstruir BLOB binarios; no se debe asumir que `BLOB_APPEND(NULL, ...)` preserva el subtipo binario. La restauración rechaza explícitamente crear una base Firebird desde una conexión existente. Pendiente: volcado Firebird completo, estrategia para BLOB que excedan el límite de texto SQL, cargas por lotes, pruebas de ida y vuelta contra Firebird 4/5 y activación de `SqlDump`. El escritor ya usa `BLOB_APPEND` para reconstruir BLOB en Firebird 4.0.2+ y conserva concatenación como fallback para 4.0.0/4.0.1; falta validar el round-trip y resolver el límite de tamaño total de sentencia. La sincronización de identity ya está implementada en el generador del dump; su prueba de integración está pendiente de CI. Los cambios incrementales están en `562c68b`, `69991bf`, `c0421cf`, `c208456`, `7352b47`, `29c1767`, `36f4730`, `ddb3c74`/`375ba4d`, `72b238f`, `d4df992`, `d366f50`, `6fff585`, `a2b941b`, `4c6fbd1` y `b88562b`.

**Implementación del volcado (12-12-2026, aún no funcional como exportador completo):** se añadió `firebird/dump.rs` con una primera etapa de DDL de tablas y vistas, reutilizando `build_table_ddl()` para no duplicar la introspección de columnas y restricciones. La selección de tablas respeta el filtro solicitado sin distinguir mayúsculas/minúsculas. La etapa se mantiene aislada y no está conectada al comando público ni a `EngineFeature::SqlDump`. No incluye todavía datos, FKs diferidas, generadores, rutinas, triggers ni restauración. Se añadieron índices independientes simples (incluidos únicos y descendentes), excluyendo los índices asociados a restricciones para evitar duplicados. Los índices inactivos, basados en expresiones y parciales se omiten con advertencia; la detección de índices parciales consulta primero el catálogo `RDB$RELATION_FIELDS`, evitando usar un error SQL genérico como mecanismo de detección de versión entre Firebird 4 y 5. Los `DROP` se omiten deliberadamente mientras no exista ordenación por dependencias; el resultado informa esta limitación. Se añadieron protección contra el fallback genérico y una prueba que mantiene la feature desactivada. La CI del commit `fbaf70a` pasó los 11 jobs (Rust en Ubuntu/Windows/macOS, frontend, PHP y motores de integración). No se considera exportador completo ni probado contra instancias reales Firebird 4/5.


**Estado actualizado (12-12-2026):** la etapa de estructura ya exporta dominios definidos por el usuario, tablas, índices independientes compatibles, claves foráneas y vistas. Las vistas se ordenan topológicamente con `RDB$DEPENDENCIES`; si un filtro excluye una tabla o vista necesaria, la vista dependiente se omite con advertencia en lugar de generar SQL que no pueda restaurarse. Las pruebas de integración de dominios y claves foráneas pasaron contra Firebird 4 y 5; la prueba de vistas encadenadas y selección filtrada se añadió en el commit `0a75324` y está pendiente de validación CI. Las claves foráneas se escriben después de las relaciones e índices en esta etapa provisional; al implementar la carga de datos se moverán después de los INSERT. La detección de `gbak` local se añadió separadamente: identifica el ejecutable y su versión, pero todavía no ejecuta backups/restores. **`SqlDump` continúa deshabilitado y la fase 5 no está terminada.**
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

- [ ] Detección de permisos al conectar y lista de features dinámica.
- [ ] Cada fila de la tabla anterior, activada en `features.rs` cuando esté lista.

### Fase 7. Túnel PHP con `pdo_firebird` · riesgo medio

- [ ] `tunnel/pyro_tunnel_firebird.php` con `pdo_firebird`, las mismas funciones de seguridad que `pyro_tunnel.php` (verificadas por prueba) y el mismo formato de respuesta.
- [ ] `PYRO_DEFAULT_ALLOWED_DB_PORTS = ['3050']`; otros con `PYRO_TUNNEL_ALLOWED_DB_PORTS` o `$allowedDbPorts`.
- [ ] PHP < 8.4: `SET BIND` a tipos clásicos al abrir la sesión (D8). `readOnly=1` con `SET TRANSACTION READ ONLY`.
- [ ] `tunnel.rs`, `tunnel_script.rs` y `SaveTunnelScriptModal`.
- [ ] Mensaje claro si falta `pdo_firebird` o `fbclient`, antes de cualquier otra cosa.
- [ ] Copiar el script idéntico a `cgarciagl/Tunel-For-Python` y revisar que los cinco scripts sigan iguales.

### Fase 8. Pulido y fin de la beta · riesgo bajo

- [ ] `advisor.rs`, `masking.rs`, `test_data.rs`, `diff.rs`, `migration.rs` con sintaxis Firebird.
- [ ] Demo con Docker en `docs/demo/firebird/` (`firebirdsql/firebird:5` con la base de ejemplo `employee`, que trae Firebird) y capturas de la app real en es/en.
- [ ] Pruebas E2E con el binario Tauri (`scripts/e2e/firebird-e2e.mjs`, tauri-driver + Xvfb), como Oracle.
- [ ] Job `firebird-integration` en `ci.yml` con Firebird 4 y 5; borrar `spikes/firebird-driver`.
- [ ] Quitar «beta» del README y las notas.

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
