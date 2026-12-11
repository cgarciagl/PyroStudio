# Plan: soporte de Oracle en PyroStudio

> **Documento histórico de planificación.** El soporte de Oracle descrito en este plan (fases 0 a 8, incluyendo backend puro en Rust con `oracledb`, túnel `pyro_tunnel_oci.php`, herramientas de servidor con detección dinámica de privilegios, transferencias/volcado y demo Docker en `docs/demo/oracle/`) **ya está implementado en `main`**. Las secciones y diagramas siguientes conservan la redacción original de diseño como referencia; cada fase incluye su nota «Hecho». Pendientes registrados: pruebas E2E con el binario Tauri (`tauri-driver` + `Xvfb`), capturas visuales de escritorio, TLS directo (TCPS) y sincronizar `pyro_tunnel_oci.php` en el repositorio externo `cgarciagl/Tunel-For-Python`.

*Plan original por fases (diciembre 2026), basado en `main` al commit `615b254`.*

## 1. Resumen

> **Objetivo:** una **«Oracle beta» experimental en una versión 2.x** (conexión, árbol, editor, rejilla, diseñador, diagrama ER y «Generar dataset Ragnos»), porque Ragnos ya soporta Oracle y PyroStudio debe poder generar datasets desde esquemas Oracle. Después vienen volcado, transferencia, herramientas de servidor y túnel PHP. Todo se desarrolla en `main` detrás del motor nuevo, sin cambiar nada para MariaDB/MySQL, SQLite ni PostgreSQL.

La arquitectura multi-motor que dejó PostgreSQL (`DbEngine`, `Dialect` con `DdlRules`, `SchemaIntrospector`, `EngineFeature`, `type_mapping.rs`) sirve tal cual: Oracle es un cuarto valor de `DbEngine`. La diferencia grande con PostgreSQL es que **sqlx no soporta Oracle**, así que el backend se escribe sobre otro crate y no reutiliza `sqlx_support.rs`. Por eso la fase 0 es una prueba corta del driver antes de comprometer nada.

Tamaño de referencia: hoy hay ~135 ramas `DbEngine::Postgres` en Rust y ~76 comparaciones con `'postgres'` en el frontend. Oracle tocará más o menos los mismos lugares.

## 2. Dónde entra Oracle

```mermaid
flowchart TB
    UI[Frontend React<br/>capabilitiesStore · sqlDialect.ts · ddl/*]
    UI -->|invoke| CMD[Comandos Tauri / service.rs]
    CMD --> ENG{{DbEngine<br/>MySql · Sqlite · Postgres · <b>Oracle</b>}}
    ENG --> DIA[Dialect + DdlRules]
    ENG --> INT[SchemaIntrospector]
    ENG --> FEAT[EngineFeature]
    ENG --> TM[type_mapping.rs<br/>LogicalType]
    CMD --> BK[DatabaseBackend]
    BK --> SQLX[sqlx<br/>MySQL · SQLite · PG]
    BK --> ORA[<b>oracle/ backend</b><br/>oracle-rs u oracledb<br/>Rust puro, sin Instant Client]
    BK --> TUN[tunnel.rs → PHP]
    TUN -.fase 7.-> P4[<b>pyro_tunnel_oci.php · oci8</b>]
    ORA --> DB[(Oracle 12.2+)]
    style ORA fill:#fde2c8,stroke:#e8590c
    style P4 fill:#fde2c8,stroke:#e8590c
```

| Pieza | Archivo | Para Oracle |
|---|---|---|
| Motor | `db/engine.rs` | Agregar `Oracle` (`"oracle"` en serde) |
| Ejecución | `db/backend.rs` | Implementar `oracle/backend.rs` sin sqlx |
| Dialecto | `db/dialect.rs` | `OracleDialect`: comillas dobles, `MERGE` en lugar de upsert, `FETCH FIRST` |
| Introspección | `db/introspect.rs` | `oracle/introspector.rs` sobre vistas `ALL_*` |
| Tipos | `db/type_mapping.rs` | Un parse y un render de tipos Oracle |
| Funciones | `db/features.rs` | Lista nueva, creciendo por fases |
| Editor | `src/services/sqlDialect.ts`, `sqlFormat.ts` | `PLSQL` de `@codemirror/lang-sql`, `plsql` de `sql-formatter` |
| DDL frontend | `src/services/ddl/` | `oracleDdl.ts` |
| Ragnos | `db/ragnos/` | Mapeo de tipos Oracle a campos de Ragnos |

## 3. Decisiones

### D1. Driver (se decide en la fase 0)

| | [oracle-rs](https://docs.rs/crate/oracle-rs/latest) | [oracledb](https://docs.rs/crate/oracledb/latest) | [oracle](https://docs.rs/crate/oracle/latest) |
|---|---|---|---|
| Quién | Comunidad | Oracle | Comunidad (sobre ODPI-C) |
| Instant Client | No | No | **Sí, en cada equipo** |
| Async | Sí, tokio | No (iría en `spawn_blocking`) | No |
| Madurez | 0.1.x (dic 2025 →) | 26.0.0-beta (nov 2026) | Estable |
| Versiones de BD | 12.1+ | 12, 18, 19, 21, 26 | Todas |

El crate `oracle` queda descartado: obligar a instalar Instant Client rompe la distribución en Windows, Linux y macOS. Entre los dos en Rust puro, **oracle-rs encaja mejor** (async, como el resto del backend) y **oracledb tiene mejor respaldo**. La fase 0 prueba los dos con la misma lista.

### D2. Esquema = nivel «database» de PyroStudio

En Oracle un esquema es un usuario, y una conexión entra a una base (o a una PDB) por **nombre de servicio**. Igual que en PostgreSQL:

```mermaid
flowchart LR
    C["Perfil: host, puerto 1521,<br/>usuario, <b>servicio = FREEPDB1</b>"] --> S1["HR (nivel 'database' de Pyro)"]
    C --> S2["VENTAS"]
    C --> S3["... solo esquemas con objetos visibles"]
    S1 --> T1[EMPLOYEES]
    S1 --> T2[DEPARTMENTS]
```

- El esquema activo se fija con `ALTER SESSION SET CURRENT_SCHEMA = ...` (el equivalente al `USE` / `search_path`).
- `list_databases` muestra solo esquemas con objetos visibles para el usuario y oculta los del sistema (`SYS`, `SYSTEM`, `XDB`, `MDSYS`, etc., con `ORACLE_MAINTAINED = 'Y'` desde 12c).
- Perfil: servicio (por defecto) o SID, y una cadena Easy Connect opcional. TCPS y wallet quedan para después de la beta.

### D3. Versión mínima: Oracle 12.2

12.2 trae identificadores de hasta 128 bytes, columnas identity, `FETCH FIRST`, `ORACLE_MAINTAINED` y `DBMS_METADATA` completo. Versiones anteriores no se prueban ni se bloquean. CI usa `gvenzl/oracle-free` (23ai). Con `gvenzl/oracle-xe:21` se cubre una versión anterior si hace falta.

### D4. Mayúsculas y comillas

Los nombres sin comillas se guardan en MAYÚSCULAS. PyroStudio siempre cita los nombres que lee del catálogo, así que se usan tal cual. En el diseñador, una tabla nueva escrita en minúsculas se propone en MAYÚSCULAS, con aviso, para que después se pueda consultar sin comillas.

### D5. Cadena vacía = NULL

Oracle guarda `''` como `NULL`. La rejilla y el editor de registros lo avisan al editar texto, y la transferencia desde otros motores lo menciona en el resumen.

## 4. Fases

```mermaid
flowchart LR
    F0[F0 Prueba del driver] --> F1[F1 Conexión y editor]
    F1 --> F2[F2 Explorador, rejilla y tipos]
    F2 --> F3[F3 Edición y diseñador]
    F3 --> F4[F4 Dataset Ragnos, ER e IA]
    F4 --> BETA{{Oracle beta 2.x}}
    BETA --> F5[F5 Volcado y transferencia]
    BETA --> F6[F6 Herramientas de servidor]
    F5 --> F7[F7 Túnel PHP oci8]
    F6 --> F8[F8 Pulido y fin de la beta]
    F7 --> F8
    style BETA fill:#d3f9d8,stroke:#2b8a3e
```

### Fase 0. Prueba corta del driver · riesgo alto (decide todo lo demás)

Un ejemplo aislado en `spikes/oracle-driver/` contra `gvenzl/oracle-free`, con **oracle-rs** y con **oracledb**:

- [x] Conectar por servicio y por Easy Connect, con usuario normal (sin privilegios de DBA).
- [x] Ejecutar consultas y leer **cualquier tipo como texto** para la rejilla: `NUMBER` grande sin perder precisión, `BINARY_DOUBLE`, `DATE`, `TIMESTAMP WITH TIME ZONE`, `INTERVAL`, `RAW`, `CLOB`, `BLOB`, `NCHAR`/`NVARCHAR2`, `ROWID`, `JSON` (21c+), `BOOLEAN` (23ai), `XMLType` y `LONG`. *XMLType no: va con `XMLSERIALIZE` (ver D1).*
- [x] Leer filas en streaming (cursor con prefetch) sin cargar todo en memoria.
- [x] Bloques PL/SQL anónimos, `DBMS_OUTPUT`, `CREATE PROCEDURE` y errores con código `ORA-xxxxx`. *Sin posición del error (ver D1).*
- [x] Transacciones: commit, rollback y DDL que hace commit implícito.
- [x] Cancelar una consulta larga sin cerrar la conexión. *Sin break a pedido (ver D1).*
- [x] Pool de conexiones o una forma de crear varias sesiones a la vez.
- [x] Compila sin dependencias de sistema en Windows, Linux y macOS.
- [x] Job de CI con `gvenzl/oracle-free` y `PYRO_TEST_ORACLE_URL`: `.github/workflows/oracle-spike.yml` (Oracle 23 Free y 21 XE). En la fase 1 pasa a `ci.yml` como `oracle-integration` con las pruebas del backend real.
- [x] **Decisión D1** anotada aquí con lo que faltó en cada crate.

Si ninguno de los dos aguanta, se pausa el plan hasta que madure uno.

> **Hecho (fase 0, 2026-12-08). Decisión D1: `oracledb` 26.0.0-beta.6, versión fijada con `=`.** Probado contra Oracle 23.26 Free (local y CI) y 21c XE (CI); compila en Windows, macOS y Linux sin Instant Client ([ejecución](https://github.com/cgarciagl/PyroStudio/actions/runs/48005754539)). Trae `aws-lc-sys` (código C compilado con `cc`), que en los tres runners compiló sin instalar nada.
>
> **oracle-rs 0.1.7, descartado.** Un error de SQL (`ORA-00900`, `ORA-00942`) hace que el servidor cierre la conexión, sin código de error. Una columna XMLType desincroniza el protocolo y mata la conexión. `BINARY_DOUBLE`, `BINARY_FLOAT`, `INTERVAL`, `BOOLEAN` y `NVARCHAR2` llegan como bytes basura. `fetch_more` se detiene tras las primeras 100 filas (100 de 200 000). `DBMS_OUTPUT.GET_LINE` no devuelve nada, `ALTER SESSION` falla y un `UPDATE ... WHERE ROWID = :1` cierra la conexión. No hay forma de cancelar.
>
> **oracledb: lo que pasa y lo que falta.**
> - Tipos: todos llegan bien, `NUMBER` como texto exacto, LOBs completos en línea y `LONG` también. **XMLType no está soportado**: da error y la conexión sigue sirviendo, así que la rejilla debe pedir esas columnas con `XMLSERIALIZE(CONTENT col)`.
> - Streaming: 200 000 filas en 0,19 s, la primera a los 6 ms.
> - Errores: `ORA-xxxxx` con código y la conexión sigue viva, pero **sin posición** del error, así que el editor no puede marcar dónde falló.
> - PL/SQL: bloques con `;` internos, `DBMS_OUTPUT` por `GET_LINE`; un procedimiento que compila con errores no falla, avisa por `last_warning()` (hay que mostrarlo).
> - **Cancelar:** no hay break a pedido. Opciones para la fase 1: `ALTER SYSTEM CANCEL SQL 'sid, serial'` desde otra sesión (da `ORA-01013` y la conexión sigue viva, pero pide privilegio `ALTER SYSTEM`) o, sin privilegio, abandonar esa conexión. `set_call_timeout` sí corta y deja la conexión usable.
> - Es **síncrono**: cada llamada va en `tokio::task::spawn_blocking`. `Connection` se comparte con `Arc` entre hilos y el crate trae pool propio (`create_pool`).
> - Catálogo: la primera llamada a `DBMS_METADATA.GET_DDL` tarda 10 a 16 s (en frío) y un join `ALL_CONSTRAINTS` + `ALL_CONS_COLUMNS` tarda 1,5 s. El introspector debe evitar joins pesados del diccionario y traer el DDL bajo demanda.

### Fase 1. Conexión y editor de consultas · riesgo medio

- [x] `DbEngine::Oracle`, `OracleDialect`, `oracle/{mod,connect,backend,row,sql,introspector}.rs`. SSH igual que los demás (es TCP).
- [x] `ConnectionModal` / `useConnectionForm.ts`: motor Oracle, puerto 1521, servicio o SID, Easy Connect. *El campo de base de datos es el servicio (por omisión `FREEPDB1`); el host acepta también `host:puerto/servicio` o un descriptor `(DESCRIPTION=...)`, que sirve para SID.*
- [x] `capabilities.rs`: variante Oracle, versión desde `PRODUCT_COMPONENT_VERSION` o `V$VERSION` (con alternativa si no hay permiso). *`VERSION_FULL` (18c+) con alternativa a `VERSION`.*
- [x] Ejecución, scripts, streaming, transacciones (`supports_transactions = true`), cancelación con el break del driver. *Cancelación con `ALTER SYSTEM CANCEL SQL` desde otra sesión (ver nota).*
- [x] Paginación de la rejilla con `OFFSET n ROWS FETCH NEXT m ROWS ONLY`. *`Dialect::page_clause`; sin orden pedido, la rejilla ordena por la clave primaria.*
- [x] Editor: dialecto `PLSQL` de CodeMirror, formateador `plsql`, consulta inicial (`SELECT * FROM dual`). *La consulta inicial lista las tablas del esquema actual.*
- [x] **Separador de sentencias** (`sqlStatementExtractor.ts` y `restore.rs`): `;` termina SQL normal, pero `CREATE [OR REPLACE] PROCEDURE/FUNCTION/PACKAGE/TRIGGER/TYPE` y los bloques `DECLARE`/`BEGIN` llevan `;` dentro y terminan con `/` en una línea sola. Más `q'[...]'` y comillas dobles. Es la pieza más propensa a bugs, igual que `$$` en PG. *`oracle/sql.rs` (`split_script`) y `src/services/oracleStatements.ts`, con las mismas pruebas.*
- [x] `safe_mode.rs` / `read_only.rs`: reconocer `MERGE`, `BEGIN ... END`, `CALL`, `EXEC`, `TRUNCATE`, `PURGE`, `FLASHBACK`. Oracle no tiene un modo de solo lectura por sesión: usar `SET TRANSACTION READ ONLY` al iniciar cada transacción y documentar el límite. *`read_only.rs` solo deja pasar lecturas (lista blanca), así que esas sentencias ya se rechazan.*
- [x] `DBMS_OUTPUT` se muestra en la pestaña de mensajes del editor. *Los errores de compilación de un `CREATE PROCEDURE` salen como aviso, con línea y columna de `USER_ERRORS`.*

> **Hecho (fase 1, 2026-12-08).** 22 pruebas contra Oracle 23 Free (`db::oracle`), job `oracle-integration` en `ci.yml` con 23 Free y 21 XE.
>
> - **Conexiones:** pool propio sobre conexiones del driver (el pool de `oracledb` no deja descartar una sesión con estado alterado), 8 por sesión, cada llamada en `spawn_blocking`. Cada sesión fija `NLS_DATE_FORMAT` y compañía en ISO, así la rejilla escribe fechas como texto y Oracle las convierte.
> - **Autocommit emulado:** cada sentencia del editor hace commit al terminar; un script con `COMMIT`, `ROLLBACK` o `SAVEPOINT` maneja su propia transacción y lo que quede abierto al final se deshace. El modo de transacción manual del editor usa una sesión propia sin commit.
> - **Solo lectura:** además de la lista blanca, toda sentencia que no es `SELECT`/`WITH` corre dentro de `SET TRANSACTION READ ONLY` (el servidor responde `ORA-01456`). Las consultas no lo usan: una transacción de solo lectura falla con `ORA-01466` en tablas recién modificadas.
> - **Cancelar** pide el privilegio `ALTER SYSTEM`; sin él, el editor muestra ese motivo.
> - **Valores en la rejilla:** decimales exactos como texto (enteros hasta 2^53 como número), JSON como texto, `TIMESTAMP WITH TIME ZONE` como el mismo instante en UTC (el driver no conserva el desfase original; se revisa en la fase 2).
> - **Pendiente para otras fases:** TLS (TCPS) todavía no (usar SSH); el túnel HTTP se rechaza con un aviso; el diseñador del frontend genera DDL Oracle básico (`MODIFY`), la migración completa va en la fase 3; volcado, transferencia y herramientas de servidor siguen sin Oracle.

### Fase 2. Explorador, rejilla y tipos · riesgo medio

- [x] `oracle/introspector.rs`: esquemas, tablas, vistas, vistas materializadas, columnas (`ALL_TAB_COLUMNS` + `ALL_COL_COMMENTS`), PK/UK/FK (`ALL_CONSTRAINTS` + `ALL_CONS_COLUMNS`), índices (`ALL_INDEXES` + `ALL_IND_COLUMNS`), triggers, sinónimos y autocompletado.
- [x] `table_storage`: `DBMS_METADATA.GET_DDL`, con `SET_TRANSFORM_PARAM` para quitar `STORAGE`/`TABLESPACE`. Ventaja sobre PG: no hay que reconstruir el DDL a mano.
- [x] Rejilla y `CellInspectorDrawer` con los tipos de Oracle:

| Tipo Oracle | Se muestra | Edición |
|---|---|---|
| `NUMBER(p,s)` | texto, sin perder precisión | texto |
| `NUMBER(1)` | número | número (Ragnos lo puede tratar como booleano) |
| `VARCHAR2`, `NVARCHAR2`, `CHAR` | texto | texto, con aviso de cadena vacía = NULL |
| `DATE` | fecha **con hora** | fecha y hora |
| `TIMESTAMP [WITH [LOCAL] TIME ZONE]`, `INTERVAL` | texto | texto |
| `CLOB`, `NCLOB` | texto | inspector de texto |
| `BLOB`, `RAW` | hex | igual que BLOB |
| `JSON` (21c+) | JSON | inspector JSON |
| `BOOLEAN` (23ai) | booleano | casilla |
| `XMLType`, `LONG`, `SDO_GEOMETRY`, tipos de objeto | texto, solo lectura | — |

- [x] Filas sin PK: acotar `UPDATE`/`DELETE` con `ROWID` (como `ctid` en PG). `ROWID` es estable mientras la fila no se mueva, así que alcanza para la edición en la rejilla.
- [x] `src/utils/columnTypes.ts`: clasificar los tipos de Oracle.

> **Hecho (fase 2, 2026-12-08).** 23 pruebas contra Oracle 23 Free; CI con 23 Free y 21 XE.
>
> - **Autocompletado:** incluye los sinónimos privados del esquema con las columnas de su objeto.
> - **Rejilla:** `TIMESTAMP WITH TIME ZONE` se lee con `TO_CHAR` y conserva su desfase (`2026-12-08 13:45:10.0 -06:00`; la fracción mínima `.0` hace que Oracle acepte el texto de vuelta como llave). `RAW` se muestra en hex y vuelve con la conversión implícita. `XMLType`, `LONG`, `LONG RAW`, `BFILE`, `SDO_GEOMETRY`, `ANYDATA` y `ROWID` son de solo lectura. `NUMBER(p)`/`NUMBER(p,0)` cuentan como enteros; `BINARY_DOUBLE` y `FLOAT` como numéricos. `JSON` y `BOOLEAN` usan el inspector JSON y la casilla de siempre.
> - **Filas sin PK:** `UPDATE`/`DELETE` se acotan con `... AND ROWID = (SELECT ROWID ... AND ROWNUM = 1)`. En vistas (sin `ROWID`) sigue la regla general: si la llave toca más de una fila, se deshace. `CLOB`/`NCLOB` se comparan con `DBMS_LOB.COMPARE`; `BLOB`, `LONG`, `XMLType`, `JSON` y espaciales se quitan de la llave.
> - **Pendiente:** el aviso "cadena vacía = NULL" al editar `VARCHAR2` pasa a la fase 3 (edición de datos).

### Fase 3. Edición de datos y diseño de tablas · riesgo alto

- [x] `update_cell` / `delete_row` / `EditRecordModal` con `RETURNING ... INTO` o releyendo por `ROWID`.
- [x] `DdlRules` de Oracle: `ALTER TABLE ... MODIFY (col ...)`, `RENAME COLUMN`, `DROP CONSTRAINT`, sin posición de columna, **DDL no transaccional** (cada sentencia hace commit, como en MySQL: el diseñador aplica paso a paso y avisa si uno falla).
- [x] `schema_design.rs` / `column_change.rs`: identity (`GENERATED BY DEFAULT AS IDENTITY`), `DEFAULT`, `NOT NULL`, `COMMENT ON TABLE/COLUMN`, PK/FK/UK, `CHECK`.
- [x] `type_mapping.rs`: parse y render de tipos Oracle (`VARCHAR2(n CHAR)`, `NUMBER(p,s)`, `CLOB`, `TIMESTAMP`, etc.).
- [x] `src/services/ddl/oracleDdl.ts` y presets de columnas (id identity, `VARCHAR2(255 CHAR)`, `NUMBER(10,2)`, `DATE`, `CLOB`).
- [x] Gestor de índices: normal, `UNIQUE`, `BITMAP`, por función.
- [x] Renombrar y borrar tablas (`DROP TABLE ... CASCADE CONSTRAINTS`; `PURGE` opcional por la papelera de reciclaje).

> **Hecho (fase 3, 2026-12-08).** Prueba `schema_designer_migrates_step_by_step` contra Oracle 23 Free, más índices y borrado de tablas.
>
> - **Diseñador:** `DdlRules` de Oracle con `ModifyColumn::Parenthesized`: `MODIFY (col tipo DEFAULT … NULL)` solo con lo que cambió (repetir la nulabilidad actual falla con ORA-01442/01451), `DEFAULT NULL` para quitar un default, `ADD` en vez de `ADD COLUMN`, `DEFAULT` antes de `NOT NULL`, `DROP PRIMARY KEY` y `ADD PRIMARY KEY` por separado, `COMMENT ON COLUMN ... IS ''`. Las llaves foráneas solo llevan `ON DELETE CASCADE | SET NULL` (sin `ON UPDATE`).
> - **Identity:** una columna nueva con identidad se agrega en un paso y Oracle numera las filas existentes; convertir una columna existente en identidad se rechaza con un mensaje claro, porque Oracle no lo permite.
> - **Mayúsculas (D4):** tablas y columnas nuevas escritas en minúsculas se crean en MAYÚSCULAS, con aviso.
> - **Sin transacciones de DDL:** si un paso falla, el error dice cuántas sentencias ya se aplicaron.
> - **Tipos:** el catálogo devuelve `VARCHAR2(80)` (BYTE es la unidad por defecto) y `TIMESTAMP` sin `(6)`, y el diseñador trata `VARCHAR2`/`VARCHAR` y `NUMBER(p,0)`/`NUMBER(p)` como iguales, así que un diseño sin cambios no genera nada. Achicar un `NUMBER` con datos falla en Oracle (ORA-01440); el diseñador ya lo advierte como posible pérdida de precisión.
> - **Edición de filas:** en tablas sin PK, los cambios pendientes de la rejilla comparan los CLOB con `DBMS_LOB.COMPARE` y dejan fuera de la llave BLOB, LONG, XMLType y JSON (como ya hacía el backend). El registro nuevo se relee recargando la página, así que no hace falta `RETURNING`. La rejilla y el editor de registros avisan que la cadena vacía se guarda como NULL (D5).
> - **Índices:** normal, `UNIQUE`, `BITMAP` y por función (una expresión como `UPPER("NAME")` en el gestor de índices). Oracle no tiene comentarios de índice: el campo se oculta.
> - **Tablas:** `DROP TABLE ... CASCADE CONSTRAINTS` (se lleva las FKs de otras tablas; queda en la papelera de reciclaje, sin `PURGE`).
> - **Presets:** id `NUMBER(19)` identity, UUID `RAW(16) DEFAULT SYS_GUID()`, código `VARCHAR2(50)`, con nombres en mayúsculas.
> - `CHECK` y `UNIQUE` siguen como en los demás motores: el diseñador visual no los modela; se crean desde el editor SQL o el gestor de índices.

### Fase 4. Dataset Ragnos, diagrama ER e IA · riesgo medio → **Oracle beta**

- [x] `db/ragnos/`: `normalize_type` / `map_column` para tipos Oracle (`VARCHAR2` → text con `max_length`, `NUMBER(p,0)` → integer, `NUMBER(p,s)` → decimal, `DATE`/`TIMESTAMP` → date/datetime, `CLOB` → textarea, `NUMBER(1)` → ¿booleano?), identity como autoincremento y defaults de `DATA_DEFAULT`.
- [x] **Comparar con el soporte de Oracle que ya tiene Ragnos** (lo que lee `ragnos:make` desde Oracle y cómo mapea cada tipo) para que el dataset de PyroStudio y el de Ragnos coincidan. Las dudas o cambios al formato de la spec se le pasan a Carlos; no se inventan.
- [x] Pruebas de `ragnos` con `PYRO_TEST_ORACLE_URL` (esquema de ejemplo con FK, identity, `NUMBER(1)`, `CLOB`).
- [x] Diagrama ER: funciona con el introspector. FKs hacia otro esquema con `referenced_schema`, como en PG.
- [x] IA: prompt con dialecto Oracle (`FETCH FIRST`, sin `LIMIT`, `dual`, MAYÚSCULAS) y reglas de seguridad para PL/SQL.
- [x] `EXPLAIN` básico: `EXPLAIN PLAN FOR` + `DBMS_XPLAN.DISPLAY` mostrado como texto en la pestaña del plan (el árbol visual va en la fase 6).
- [x] README y notas de versión: «Oracle (beta experimental)», con sus límites.

> **Hecho (fase 4, 2026-12-08).** Pruebas contra Oracle 23 Free y 21 XE: dataset Ragnos del fixture compartido, diagrama ER y contexto de IA, `EXPLAIN PLAN`.
>
> - **Ragnos** (comparado con `ControllerGenerator::normalizeType` y `OCI8\Connection::_fieldData` de Ragnos f355148): `NUMBER(1)` → switch, `NUMBER(p)`/`INTEGER` → number + integer, `NUMBER(p,s)` y `NUMBER` → money + decimal, `VARCHAR2(n [CHAR])` → max_length[n], `CLOB` → textarea, `DATE` → date (como Ragnos, aunque Oracle guarde la hora), `TIMESTAMP` → datetime, identity → autoIncrement. Los nombres siguen `OracleNames::ragnos`: MAYÚSCULAS sin comillas → minúsculas (`MSRP` → `msrp`), mezcla tal cual (`productLine`); la tabla pedida en minúsculas se busca en MAYÚSCULAS. Oracle no tiene enum: esas columnas quedan como texto, igual que en Ragnos.
> - **ER e IA:** funcionan con el introspector. El prompt suma reglas de PL/SQL (un bloque, `EXECUTE IMMEDIATE` o `DBMS_*` nunca es de solo lectura; sin DDL escondido en SQL dinámico). Las muestras del agente usan `FETCH FIRST`. El agente (DatabaseAgent) sigue apagado para Oracle.
> - **EXPLAIN:** `EXPLAIN PLAN SET STATEMENT_ID ... FOR` en una sesión fija, filas de `PLAN_TABLE` al formato de la vista del plan y `DBMS_XPLAN.DISPLAY` como texto. `EXPLAIN PLAN` corre también en conexiones de solo lectura: solo llena la tabla temporal `PLAN_TABLE` y nunca ejecuta la sentencia.
> - **Además:** al transferir a MySQL el texto sin límite (CLOB, `text` de PG y SQLite) pasa a `LONGTEXT`, no a `TEXT` (64 KB), decidido con Carlos.
> - README (es/en), RAGNOS.md y las notas de la 2.0 mencionan «Oracle (beta experimental)» con sus límites.

**Con las fases 0 a 4 se publica la «Oracle beta» en una 2.x.** La versión, el tag y la release los hace Carlos.

### Fase 5. Volcado, restauración y transferencia · riesgo alto

- [x] `oracle/dump.rs`: volcado propio dentro de una transacción `READ ONLY` (o `SERIALIZABLE`) con: secuencias → tablas sin FKs (DDL de `DBMS_METADATA`) → datos con `INSERT` (o `INSERT ALL` por lotes) → índices → FKs → comentarios → vistas → rutinas y paquetes → triggers. Nombres sin esquema para restaurar en cualquiera. Data Pump queda fuera (corre en el servidor).
- [x] Restauración con el separador de la fase 1 (bloques con `/`).
- [x] `transfer.rs` / `data_compare.rs`: Oracle ↔ MariaDB ↔ PostgreSQL ↔ SQLite con `LogicalType`. Cadena vacía = NULL en el resumen. Identity ajustada tras copiar (`ALTER TABLE ... MODIFY ... START WITH LIMIT VALUE`).
- [x] Excel: importar crea tablas con tipos Oracle, exportar igual que los demás.
- [x] Feature `SqlDump` activa en Oracle.

> **Hecho (fase 5).** `oracle/dump.rs` lee todo en una transacción `READ ONLY` con transformaciones de sesión de `DBMS_METADATA` (sin almacenamiento, sin dueño, FKs aparte). Orden: secuencias → tablas → datos (`INSERT ALL`; identity `ALWAYS` pasa a `BY DEFAULT` durante la carga y sigue con `START WITH LIMIT VALUE`; `BLOB` de más de 2000 bytes con bloques PL/SQL) → tipos, funciones y paquetes (`ALL_SOURCE`) → índices y FKs → comentarios → vistas y vistas materializadas → triggers. El archivo empieza con `SET DEFINE OFF` y `SET SQLBLANKLINES ON` para SQL*Plus; el separador de PyroStudio (Rust y frontend) se salta esos comandos. La restauración nunca crea el esquema (son usuarios) y avisa si no existe.
> Transferencias: lectura con `FETCH FIRST`/`OFFSET`, `BLOB` en hexadecimal sin límite (alias `__pyro_hex_N`), escritura en `INSERT ALL` con literales tipados, `IF [NOT] EXISTS` reescrito para Oracle 21 y la identity se ajusta al final. Los índices por función solo viajan de Oracle a Oracle. DECIDIDO por Carlos: los nombres toman el caso del destino (`transfer::target_case`): todo MAYÚSCULAS saliendo de Oracle pasa a minúsculas, todo minúsculas entrando a Oracle pasa a MAYÚSCULAS; los mixtos no cambian. Comparar datos expande las claves compuestas (Oracle no tiene `(a, b) > (x, y)`). Excel: los tipos del asistente pasan por `type_mapping` y los lotes van en un bloque PL/SQL (con `INSERT ALL` todas las filas tomarían el mismo valor de identity).
> Pruebas: `dump_and_restore_round_trip`, `dumps_a_whole_schema_into_another` (necesita `PYRO_TEST_ORACLE_ADMIN_URL`), `transfers_tables_to_and_from_sqlite`, `transfers_tables_through_other_servers` (con `PYRO_TEST_PG_URL` / `PYRO_TEST_MYSQL_URL`), `imports_a_sheet_into_a_new_table`, `compares_table_data_with_composite_keys`. Un `READ ONLY` recién abierto rechaza tablas cambiadas en sus últimos segundos (ORA-01466).

### Fase 6. Herramientas de servidor · riesgo medio (depende de permisos)

Muchas vistas `V$` piden `SELECT_CATALOG_ROLE` o `SELECT ANY DICTIONARY`. Hoy `EngineFeature` es fija por motor: para Oracle hace falta **comprobar el permiso al conectar** y ocultar la pantalla (o explicar qué permiso falta) cuando no se tiene.

| EngineFeature | En Oracle | Permiso |
|---|---|---|
| AnalyzeExecution / EXPLAIN | `/*+ GATHER_PLAN_STATISTICS */` + `DBMS_XPLAN.DISPLAY_CURSOR`, siempre con `ROLLBACK`; árbol en `QueryPlanViewer` desde `PLAN_TABLE` | `V$SQL_PLAN` |
| ProcessList | `V$SESSION` + `ALTER SYSTEM CANCEL SQL` / `KILL SESSION` | `V$` + `ALTER SYSTEM` |
| LocksInspector | `V$LOCK`, `V$SESSION.BLOCKING_SESSION` | `V$` |
| SlowQueryAnalyzer | `V$SQL` ordenada por tiempo | `V$` |
| Dashboard / HealthMonitor | `V$SYSSTAT`, `V$SGA`, tablespaces (`DBA_` o `USER_TABLESPACES`) | `V$` |
| Routines | procedimientos, funciones y **paquetes** (`ALL_SOURCE`, `DBMS_METADATA`) | ninguno |
| Sequences | nativo (sin las de identity) | ninguno |
| Users | usuarios = esquemas, roles, `GRANT` de sistema y de objeto | `CREATE USER` / DBA |
| TableMaintenance | `DBMS_STATS.GATHER_TABLE_STATS`, `ALTER INDEX ... REBUILD`, `ALTER TABLE ... SHRINK SPACE` | dueño de la tabla |
| DatabaseManagement | crear/borrar esquema = `CREATE USER` / `DROP USER ... CASCADE` | DBA |
| Partitions | particionado nativo (después de la beta) | ninguno |
| No aplican | `Events` (salvo `DBMS_SCHEDULER`), `StorageEngines`, `ColumnPosition`, binlog | — |

- [x] Detección de permisos al conectar y lista de features dinámica para Oracle.
- [x] Cada fila de la tabla anterior, activada en `features.rs` cuando esté lista.

> **Hecho (fase 6, 2026-12-09).** 53 pruebas en `db::oracle::` pasando contra Oracle 23 Free (incluidas 6 pruebas de integración nuevas con usuario normal y con `PYRO_TEST_ORACLE_ADMIN_URL`).
>
> - **Permisos dinámicos (`oracle/privileges.rs`, `capabilities.rs`):** al conectar se consultan `SESSION_PRIVS` (`CREATE USER`, `DROP USER`, `ALTER SYSTEM`) y las vistas `V$SESSION`, `V$LOCK`, `V$SQL`, `V$SQL_PLAN` y `V$SYSSTAT`. Sin privilegios elevados solo se muestran `Routines`, `Sequences`, `TableMaintenance` y `Partitions` (más `Comments` y `SqlDump`); con `SELECT_CATALOG_ROLE` / DBA se activan `AnalyzeExecution`, `ProcessList`, `LocksInspector`, `SlowQueryAnalyzer`, `Dashboard`, `HealthMonitor`, `Users` y `DatabaseManagement`.
> - **EXPLAIN y `AnalyzeExecution` (`oracle/explain.rs`):** el árbol visual de `QueryPlanViewer` se construye jerárquicamente desde `(id, parent_id)` de `PLAN_TABLE`. `AnalyzeExecution` inyecta `/*+ GATHER_PLAN_STATISTICS */` (o `statistics_level = ALL` en `WITH`) en una sesión dedicada, lee telemetría real de `V$SQL_PLAN_STATISTICS_ALL` y `DBMS_XPLAN.DISPLAY_CURSOR`, y siempre ejecuta `ROLLBACK`.
> - **Monitorización `V$` (`oracle/monitor.rs`, `oracle/server.rs`):** Dashboard y métricas en vivo (`V$INSTANCE`, `V$SESSION`, `V$SGA`, `V$SYSSTAT`, `DBA_SEGMENTS`), informe de salud (sesiones, buffer cache, `DBA_TABLESPACE_USAGE_METRICS`, bloqueos, tablas sin PK y estadísticas obsoletas), analizador de consultas lentas y lista de procesos (`V$SQL` + `V$SESSION`, cancelar/matar con `ALTER SYSTEM CANCEL SQL` / `KILL SESSION ... IMMEDIATE`) e inspector de bloqueos (`V$SESSION` + `V$LOCK` + `V$TRANSACTION`).
> - **Rutinas, secuencias, mantenimiento, particiones y usuarios:** `oracle/routines.rs` soporta procedimientos, funciones y paquetes (especificación + cuerpo separados por `/`, con carpeta propia en el explorador); `oracle/sequences.rs` oculta secuencias internas de identidad (`ISEQ$$_%` / `ALL_TAB_IDENTITY_COLS`); `oracle/server.rs` implementa `DBMS_STATS.GATHER_TABLE_STATS`, `ALTER INDEX ... REBUILD`, `SHRINK SPACE CASCADE`, `VALIDATE STRUCTURE` (con respaldo a `DBMS_STATS` ante `ORA-14508` en tablas particionadas) y particiones nativas (`ALL_PART_TABLES` / `ALL_TAB_PARTITIONS`); `oracle/users.rs` gestiona usuarios/esquemas, roles y privilegios de sistema y objeto (`CREATE USER` / `ALTER USER` / `GRANT` / `REVOKE` / `DROP USER ... CASCADE`), reflejado también en `CreateDatabaseModal` y `UserManagerTab`.

### Fase 7. Túnel PHP con oci8 · riesgo medio (obligatoria)

> **Decidido por Carlos (2026-12-08):** el túnel `pyro_tunnel_oci.php` es parte obligatoria del plan, no opcional.

- [x] `tunnel/pyro_tunnel_oci.php` con la extensión `oci8`, misma seguridad que `pyro_tunnel.php` (las funciones de seguridad idénticas, verificadas por prueba) y el mismo formato de respuesta.
- [x] Puerto permitido por defecto: `PYRO_DEFAULT_ALLOWED_DB_PORTS = ['1521']` (el listener de Oracle), como el de PG usa `['5432']`; otros puertos con `PYRO_TUNNEL_ALLOWED_DB_PORTS` o `$allowedDbPorts`.
- [x] `tunnel.rs`, `tunnel_script.rs` y `SaveTunnelScriptModal`.
- [x] Copiar el script idéntico a `cgarciagl/Tunel-For-Python` y revisar que los cuatro scripts sigan iguales. *(Hecho 2026-12-11 en Tunel-For-Python 5b124b2; el cliente Python se probó contra Oracle 23 y 21.)*
- [x] Mensaje claro si falta `oci8`: casi ningún hosting compartido la trae, porque necesita Instant Client en el servidor. El script lo detecta y lo dice antes de cualquier otra cosa.

> **Hecho en PyroStudio (fase 7, 2026-12-09).** `tunnel/pyro_tunnel_oci.php` comparte bit a bit las 21 funciones de seguridad de `pyro_tunnel.php` (verificado por `php tunnel/tests/tunnel_oci_test.php`, 26/26 pruebas), usa `PYRO_DEFAULT_ALLOWED_DB_PORTS = ['1521']`, soporta Easy Connect/TNS con `TCPS`, formatos ISO de sesión, `ALTER SESSION SET CURRENT_SCHEMA`, `readOnly=1`, lotes transaccionales con `OCI_NO_AUTO_COMMIT`, LOBs y `RAW`/`BLOB` en hexadecimal, y devuelve error `203` con aviso explícito de `oci8` + Instant Client cuando falta la extensión. Integrado en `tunnel.rs`, `tunnel_script.rs`, `connection.rs`, `SaveTunnelScriptModal`, `SettingsModal` y el formulario de conexión (`es`/`en`).

### Fase 8. Pulido y fin de la beta · riesgo bajo

- [x] `advisor.rs`, `masking.rs`, `test_data.rs`, `diff.rs` (SchemaDiff con sintaxis Oracle).
- [x] Demo con Docker en `docs/demo/oracle/` (`gvenzl/oracle-free` con un esquema de ejemplo) y capturas de la app real *(capturas en es/en en `docs/screenshots/oracle-*.png`, tomadas por la prueba E2E sobre el demo)*.
- [x] Pruebas E2E con el binario Tauri (tauri-driver + Xvfb), como se hizo con PG. *(`scripts/e2e/oracle-e2e.mjs`, 11 pasos sobre el demo.)*
- [x] Quitar «beta» del README y las notas.

> **Hecho (fase 8, 2026-12-09).** `advisor.rs` califica esquemas Oracle, `diff.rs` lee vistas desde `ALL_VIEWS`, `migration.rs` genera sintaxis Oracle (`ADD`, `MODIFY`, `DROP TABLE ... CASCADE CONSTRAINTS`, FKs sin `ON UPDATE`), `test_data.rs` muestrea FKs con `FETCH FIRST` e inserta en bloques PL/SQL `BEGIN INSERT ... END;`, y se activaron `IndexAdvisor`, `SchemaDiff` y `DatabaseReports` en `features.rs` / `capabilitiesStore.ts`. Añadido demo Docker en `docs/demo/oracle/` (`docker-compose.yml` + `init.sql`) y retirada la etiqueta «beta» de `formConstants.ts`, `README.md`, `README.es.md`, `RAGNOS.md`, `RAGNOS.es.md` y las notas de la 2.0.

> **Revisión y E2E (2026-12-11).** `scripts/e2e/oracle-e2e.mjs` maneja el binario real con `tauri-driver` + `Xvfb` contra el demo: conecta por el formulario, explora el esquema, abre la rejilla, ejecuta una consulta, abre un paquete y recorre panel, bloqueos, consultas lentas, usuarios y diagrama ER, guardando una captura por paso (`PYRO_E2E_LANG=es|en`). Arregló: consulta nueva con `LIMIT` (ahora `FETCH FIRST`), la carpeta Paquetes abría el explorador de procedimientos, ejemplo de consultas lentas con SQL de MySQL, textos de MariaDB/InnoDB en rutinas, triggers y bloqueos, y la portada sin Oracle. También: contrato y túnel `oci8` con pruebas reales, EXPLAIN ANALYZE con `DBMS_SQL_TRANSLATOR.SQL_ID` y `WITH ADMIN/GRANT OPTION` en usuarios.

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
    Driver inmaduro: [0.7, 0.9]
    Separador con barra: [0.75, 0.7]
    Permisos V$: [0.85, 0.45]
    Tipos raros: [0.6, 0.4]
    Cadena vacia NULL: [0.65, 0.3]
    DDL no transaccional: [0.5, 0.55]
    Regresiones otros motores: [0.3, 0.85]
    Imagen CI pesada: [0.5, 0.25]
```

1. **Driver inmaduro.** Los dos crates en Rust puro son jóvenes. Mitigación: fase 0 con la lista completa, aislar el crate detrás de `oracle/backend.rs` para poder cambiarlo, y fijar la versión exacta en `Cargo.toml`.
2. **Separador con `/` y PL/SQL.** Un error parte un paquete a la mitad. Mitigación: pruebas en Rust y TS con paquetes, triggers y bloques reales.
3. **Permisos sobre `V$`.** Muchos usuarios no los tienen. Mitigación: detección al conectar y mensajes claros (fase 6).
4. **Regresiones en los otros motores.** Mitigación: todo detrás de `DbEngine::Oracle` y CI con los cuatro motores.
5. **DDL no transaccional.** El diseñador no puede revertir un cambio a medias. Mitigación: aplicar paso a paso, mostrar qué pasos se aplicaron y cuál falló.
6. **Imagen de CI pesada.** `gvenzl/oracle-free` pide ~2 GB de RAM y tarda en arrancar. Mitigación: un job aparte con espera de salud, que no bloquee los demás.

## 6. Cómo se prueba

- Local y CI: `docker run -d -p 1521:1521 -e ORACLE_PASSWORD=... -e APP_USER=pyro -e APP_USER_PASSWORD=... gvenzl/oracle-free` y `PYRO_TEST_ORACLE_URL`.
- Esquema de ejemplo: `HR` de Oracle (`db-sample-schemas`, licencia MIT) para el árbol, el ER y el dataset de Ragnos.
- Pruebas de ida y vuelta: crear tabla → leer DDL → recrear → comparar; volcado → restaurar → comparar datos.
