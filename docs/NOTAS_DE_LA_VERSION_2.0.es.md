# PyroStudio 2.0: notas de la versión (español)

> Traducción de [`RELEASE_NOTES_2.0.md`](RELEASE_NOTES_2.0.md), que es el texto
> oficial de la release (en inglés; el CI lo usa como cuerpo de la release de
> GitHub). Este archivo no lo lee el CI: sirve para el anuncio en español.
> Si cambias uno, cambia el otro.

## Novedad principal: PostgreSQL

PyroStudio 2.0 agrega PostgreSQL (13 o posterior; probado con 16 y 17), junto a
MariaDB/MySQL y SQLite. También llegan en esta versión [Oracle](#oracle),
[SQL Server](#sql-server), [Firebird](#firebird) y [DuckDB](#duckdb).

- **Conexión:** directa, por SSH o con el nuevo túnel HTTP
  `tunnel/pyro_tunnel_pgsql.php` (extensión `pgsql` de PHP, misma seguridad que
  el túnel de MySQL). El perfil elige la base de datos; el explorador muestra sus
  esquemas.
- **Datos:** rejilla editable (las tablas sin PK se acotan con `ctid`), tipos de
  PostgreSQL (arreglos, json/jsonb, uuid, bytea, intervalos), importación y
  exportación a Excel.
- **Esquema:** diseñador con migraciones en una sola transacción, comentarios,
  índices, llaves foráneas, vistas, funciones, procedimientos, triggers y
  secuencias.
- **Respaldo y migración:** volcado `.sql` que se restaura sin superusuario en
  cualquier esquema, a pedido o programado (de cada hora a cada semana, con
  retención, mientras la app esté abierta y conectada a esa base), transferencias con
  los demás motores y comparación de esquemas con scripts en sintaxis de PostgreSQL.
- **Diagnóstico:** panel, monitor de salud, lista de procesos, consultas lentas
  (`pg_stat_statements`), EXPLAIN visual y `EXPLAIN ANALYZE` (corre dentro de una
  transacción que se revierte, así que no deja cambios), inspector de bloqueos,
  asesor de índices y mantenimiento (VACUUM, ANALYZE, REINDEX).
- **Seguridad:** roles y privilegios (atributos, esquemas, tablas, membresías)
  aplicados en una transacción; las conexiones de solo lectura también las hace
  cumplir el servidor (`default_transaction_read_only`).
- **IA:** el asistente, el agente y los reportes escriben y analizan SQL de
  PostgreSQL.
- **Diagrama ER:** también muestra las llaves foráneas que apuntan a tablas de
  otro esquema.

## Generar datasets de Ragnos

PyroStudio 2.0 sale junto con **Ragnos 2.0**
([releases de Ragnos](https://github.com/cgarciagl/Ragnos/releases)), el framework CRUD
declarativo sobre CodeIgniter 4 del mismo autor.

- Clic derecho sobre una tabla → **Generar dataset Ragnos**: PyroStudio lee la
  tabla (MariaDB/MySQL, PostgreSQL, SQL Server, Oracle, Firebird o SQLite) y escribe una
  **spec de dataset** de Ragnos (JSON, formato v1). Ragnos la convierte en el
  controlador con `php spark ragnos:make --from-spec=archivo.json`. PyroStudio no
  escribe PHP, así que el código siempre sigue la versión de Ragnos instalada.
- Prellenado desde el esquema: obligatorio u opcional, `max_length`, enteros,
  decimales, booleanos como switch, enums como dropdown con `in_list`, fechas,
  áreas de texto, llaves foráneas como búsquedas, la clave autoincremental fuera
  del formulario y etiquetas desde los comentarios de las columnas.
- Editable antes de guardar: ruta del controlador, título, clave, campos
  (etiqueta, tipo, reglas), columnas de la grilla y su orden, orden inicial,
  permisos, entrada de menú y el controlador de cada búsqueda.
- Validada contra el JSON Schema de Ragnos con cada cambio, mostrando cada error
  con su ruta (`fields[3].type`); una spec inválida nunca se guarda.
- Guardar el `.json`, copiarlo o copiar el comando listo para pegar. Con la
  carpeta del proyecto Ragnos elegida, **Vista previa** (`--dry-run`) y **Crear**
  lo ejecutan y muestran su salida.
- La spec nunca lleva datos de conexión (host, usuario, contraseña, túnel).
- Guía: [docs/RAGNOS.es.md](https://github.com/cgarciagl/PyroStudio/blob/main/docs/RAGNOS.es.md).

## Explora tus datos: perfil, gráficas, tabla dinámica y Python

- **Perfil**, una pestaña nueva en cada tabla y en los resultados de consulta: muestra de
  cada columna su distribución, nulos, valores distintos, rango, cuartiles, atípicos y
  valores más frecuentes. Un clic en una barra, en un valor o en *Ver esas filas* filtra
  la rejilla de la tabla.
- **Histograma, dispersión y violín**, desde la nueva pestaña **Gráfica** de una tabla,
  desde el resultado de una consulta o con **Graficar esta columna** en el menú del
  encabezado de la rejilla. La gráfica sale sin configurar nada: un número da su
  histograma, dos números una dispersión con su correlación, y un número con una etiqueta
  un violín por etiqueta. Se pueden ocultar los atípicos y separar el histograma por otra
  columna.
- **De un punto a su registro:** en la dispersión, al pasar el ratón se ven la llave
  primaria y los valores del punto, y un clic abre ese registro en **Datos**. Sin llave
  primaria filtra las filas con esos mismos valores; en una consulta va a la fila en
  **Resultados**.
- **En el tiempo:** elige una fecha y un valor para verlos por día, semana, mes, trimestre
  o año. El servidor suma todas las filas de la tabla, así que los totales son exactos;
  Cancelar lo detiene.
- **Correlaciones:** un mapa de las columnas con números que se mueven juntas. Un clic en
  un cruce abre la dispersión de esa pareja.
- **Copiar o guardar cualquier gráfica** como imagen PNG.
- **Tabla dinámica**, una pestaña nueva en cada tabla y en los resultados de consulta:
  arrastra columnas a **Filas**, **Columnas** y **Valores**, como en Excel, sin escribir
  SQL. Suma, promedio, conteo, mínimo o máximo; fechas por año, trimestre, mes, día o día
  de la semana; subtotales que se pliegan y orden por cualquier columna. Un clic en una
  cifra muestra las filas que la forman. Se copia o se guarda en Excel, CSV o Parquet.
- En una tabla, el servidor suma **todas** las filas, y cambiar de suma a promedio o girar
  la tabla no vuelve a leerla. En una consulta usa las filas cargadas en el resultado. El
  límite es de 50 000 combinaciones (4 999 por túnel HTTP).
- **Explicar con IA** lee el perfil y señala qué es raro y qué conviene comprobar. Muestra
  el texto exacto antes de enviarlo: totales y porcentajes por columna, sin filas, sin
  valores mínimos ni máximos y sin valores de columnas que parecen personales.
- **Rápido en tablas grandes:** el perfil y las gráficas leen una muestra de hasta 50 000
  filas tomadas de toda la tabla, y lo indican. **Analizar toda la tabla** lee todas las
  filas, con avance y Cancelar. Con
  10 millones de filas en un MariaDB o PostgreSQL local, el perfil tardó 0.6 s y cada
  gráfica cerca de 1 s; la tabla completa, de 44 a 52 s; un cuaderno con
  todas sus filas, cerca de 1 minuto (245 MB); sus totales en el tiempo, de 4 a 6 s.
- **Abrir en Python**, para tablas y resultados de consulta: crea un cuaderno de Jupyter
  con los datos listos en pandas, en un CSV comprimido junto a él, y un primer análisis
  opcional. Las conexiones por túnel HTTP pueden leer datos en vivo con
  [`tunnel_db`](https://github.com/cgarciagl/Tunel-For-Python). Los datos personales se
  pueden enmascarar antes de guardar, eligiendo las columnas, también en consultas, y el cuaderno nunca lleva contraseñas ni tokens.
  PyroStudio no necesita Python; para abrir el cuaderno hace falta Python con Jupyter.
- Funciona en todos los motores, con conexión directa, SSH y túnel HTTP.

## Análisis local: SQL sobre tus archivos y tus tablas

Una pestaña nueva, **Análisis local**, hecha con [DuckDB](https://duckdb.org), que viene
dentro de la app: no hay nada que instalar y funciona sin conexión.

- **Consulta archivos CSV, TSV, Parquet y JSON con SQL**, también comprimidos con gzip. Los
  archivos se leen donde están y nunca se modifican. Los códigos con ceros a la izquierda,
  como los postales, se quedan como texto; los importes se suman exactos, y los CSV que
  guarda Excel en Windows conservan sus acentos.
- **Crúzalos con tus tablas:** **Traer a análisis local**, en el menú de una tabla o en el
  resultado de una consulta, copia las filas a tu computadora. Elige las columnas y una
  condición para traer solo lo que necesitas. Funciona en todos los motores, con conexión
  directa, SSH y túnel HTTP, y se pueden cruzar tablas de servidores distintos.
- **Copias locales:** guarda todo en un solo archivo `.duckdb` para seguir sin conexión, en
  esta computadora o en otra. Cada tabla recuerda de dónde salió y cuándo, y se vuelve a
  traer con **Actualizar datos**. La copia guarda los datos y el nombre de las conexiones,
  nunca servidores, usuarios ni contraseñas. No va cifrada: cuídala como cualquier otra
  exportación.
- **Los resultados** tienen la misma rejilla, el perfil, las gráficas y la tabla dinámica del
  resto de la app, y se exportan completos a Parquet o CSV.
- **Parquet en todas las exportaciones:** las tablas y los resultados de consulta también se
  guardan como Parquet, con los tipos de sus columnas, además de Excel y CSV.
- El SQL que se escribe ahí no puede llegar a otros archivos, a la red ni a tus servidores.

## Consultas desde el navegador

- La extensión **[PyroStudio Bridge](https://github.com/cgarciagl/pyrostudio-bridge)** para Chrome y Edge envía a
  PyroStudio el SQL que selecciones en una página, y lo abre si está cerrado. La consulta
  queda en una pestaña y nunca se ejecuta sola.
- Está apagado hasta que actives *Configuración > Editor SQL > Recibir consultas del
  navegador*. Solo esa extensión y la de Ragnos pueden enviar consultas; las páginas web no.

## Idiomas de la interfaz: portugués, e inglés en todas partes

- **Português (Brasil):** nuevo idioma de la interfaz, junto al español y el
  inglés. Se elige en la bienvenida o en Configuración; el asistente de IA, el
  agente y los informes también responden en portugués.
- **Los mensajes del backend siguen el idioma de la interfaz:** errores,
  advertencias, progreso, informes y títulos de diálogos del núcleo en Rust
  (conexiones, respaldos, transferencias, Excel, diseñador de esquemas, todos
  los motores) están traducidos, y el cambio de idioma se aplica al siguiente
  mensaje sin reiniciar.
- **Contenido incluido en tu idioma:** consultas guardadas de fábrica,
  snippets predeterminados, los nombres propuestos para tablas, columnas,
  vistas, rutinas y triggers nuevos, y las plantillas de rutinas y triggers.
- **El primer inicio, en tu idioma:** mientras no se haya elegido un idioma,
  PyroStudio abre en español o en portugués cuando ese es el idioma del
  sistema operativo (cualquier región), y en inglés en cualquier otro caso. El
  idioma se lee del propio sistema operativo, porque los webviews (sobre todo
  en macOS) suelen informar en-US. Una vez elegido un idioma, se conserva.
- Las pestañas abiertas (panel, salud, consultas…) cambian de idioma junto con
  la interfaz; las que renombraste conservan tu nombre.
- Los números y las fechas usan el idioma de la interfaz en lugar de la
  configuración regional del sistema.
- Dos comprobaciones automáticas lo mantienen: `cargo test` y `pnpm test`
  fallan si se escribe texto en español directamente en el código en lugar de
  en los catálogos de traducción, y `scripts/e2e/i18n-e2e.mjs` recorre toda la
  aplicación en inglés o portugués con cualquier motor y reporta el texto que
  quede en otro idioma.

## Conexiones y explorador

- Tarjetas de conexión rediseñadas, con motor, dirección, ambiente y último uso
  siempre en el mismo lugar. Las recientes van primero y la búsqueda también
  encuentra por motor.
- El formulario de conexión empieza por el motor y cabe sin desplazarse: túnel, TLS,
  carpeta y solo lectura quedan plegados hasta que hagan falta. Escape lo cierra.
- El explorador lleva arriba la conexión y la base de datos. Cambiar a otra conexión
  guardada ya no pasa por la pantalla de inicio y, si la nueva falla, la actual sigue
  abierta.
- Objetos y herramientas son pestañas separadas, un solo menú «Nuevo» lo crea todo y
  el filtro muestra solo los grupos con coincidencias. El árbol se maneja con teclado.
- Cambiar de base de datos conserva las pestañas abiertas; cada una indica su base
  cuando hay varias en uso. En PostgreSQL y SQL Server cada base del servidor recuerda
  las suyas.
- Corregido: conectar desde una tarjeta ignoraba el túnel SSH, los ajustes de TLS y el
  rol de Firebird; el menú de secuencias usaba sintaxis de MariaDB en otros motores;
  una conexión fallida contaba como reciente.

## Pantallas de uso diario más claras

- La cabecera tiene un solo buscador (Ctrl+P) para tablas, consultas y acciones, y ya
  no repite lo que muestra el explorador. La vista de tabla lleva el nombre y sus
  secciones en una fila, y el total de filas y la paginación quedan bajo la rejilla.
- Los errores de SQL dicen qué falló con palabras sencillas en los siete motores,
  marcan el lugar en la sentencia y sugieren el nombre que probablemente querías, con
  un botón que lo corrige. El mensaje original del servidor queda a un clic.
- Pestañas abiertas: la activa siempre queda a la vista y una lista las muestra todas
  cuando no caben.
- Los diálogos que eliminan o descartan empiezan en **Cancelar**: Enter ya no los
  confirma.
- Los botones con texto tienen contraste suficiente en los dos temas y los textos en
  español usan un solo tono.
- Corregido: el total de una tabla podía mostrar el tamaño de la página («100 de 100
  filas»); la barra de la rejilla se encimaba en ventanas de menos de 1280 px; una
  tabla nueva empezaba con tipos de MariaDB en otros motores; el menú Importar /
  Exportar no respondía a Escape; el botón que inserta un registro no se leía en el
  tema claro.

## Configuración, respaldos y herramientas de base de datos

- **Configuración:** una sección por tema y un solo buscador que encuentra cualquier ajuste
  o atajo; los ajustes se cambian ahí mismo, en los resultados. *Restablecer esta sección* lista lo
  que va a cambiar antes de hacerlo y los ajustes de la rejilla tienen vista previa. Los
  cambios sin guardar de la IA o de las variables de entorno ya no se pierden: al cerrar se
  pregunta si guardarlos o descartarlos.
- **Respaldar y restaurar:** un solo menú lateral para respaldo, restauración, respaldos
  programados, historial y verificación, con un ajuste por renglón. Lo poco común está en *Opciones avanzadas* y el pie
  dice qué falta y qué base se va a crear o a sobrescribir.
- **Usuarios:** cada cuenta se abre donde tiene privilegios y cada alcance
  lleva su resumen («Solo lectura», «5 de 18 privilegios»).
- **Estructura de tabla:** los botones para editar y eliminar una columna siempre están a
  la vista.
- **Exportar a SQL** usa los mismos controles que el respaldo. Se quitaron tres casillas que
  no cambiaban el archivo (llaves foráneas, transacción, INSERT de varias filas).
- **Crear tabla:** campos más anchos y el SQL se muestra a pedido.
- **Diagnóstico:** las herramientas comparten un encabezado de un renglón y Mantenimiento
  dice con palabras sencillas qué hace cada acción.
- Corregido en los respaldos en carpeta (MariaDB/MySQL): crearlos y verificarlos desde la app
  fallaba; los triggers restaurados en otra base seguían apuntando a la original; la
  comprobación para copias incrementales pedía `binlog_format = ROW`, el único formato que
  no pueden usar. Se quitó la opción de restaurar hasta una fecha exacta, que siempre
  fallaba.
- Corregido en los respaldos programados: un perfil de MariaDB/MySQL podía correr en una
  conexión a otro motor; se ignoraba el formato `.sql` del perfil; una antigüedad máxima de
  0 días ahora significa sin límite; borrar copias viejas podía eliminar las de otras bases,
  y ahora tampoco toca las que creaste a mano.

## Otras mejoras

- Editor: un `SELECT` sin `LIMIT` sobre una tabla enorme contesta en cuanto tiene las
  5 000 filas que muestra, en lugar de leer las demás. Con 4 a 8 millones de filas pasó
  de entre 9 y 40 segundos a menos de medio segundo en MariaDB/MySQL, PostgreSQL y
  SQL Server.
- Explorador: crear y borrar esquemas en PostgreSQL; MariaDB/MySQL gana
  "Borrar base de datos". Ambos piden confirmación.
- Rejilla: las columnas enum (PostgreSQL y MariaDB/MySQL) se editan con una
  lista de sus valores.
- Demo con Docker en `docs/demo/postgres/` (PostgreSQL 17 con una tienda
  repartida en dos esquemas) y capturas de PostgreSQL en el README.
- Diagnósticos del plan EXPLAIN en el idioma de la interfaz; la barra de estado
  muestra solo la versión corta de PostgreSQL.
- Comparación de esquemas: las llaves foráneas de las tablas nuevas se crean al
  final del script, cuando ya existen las tablas a las que apuntan (también en
  MariaDB/MySQL).
- Editor de consultas: botón "Ejecutar con ANALYZE" en la pestaña del plan, con
  filas estimadas contra reales por nodo (también en MariaDB, donde pide
  confirmación si la sentencia cambia datos).
- Diseñador de esquemas: conserva las llaves foráneas que apuntan a otro esquema
  al modificar la tabla.
- Datos de prueba: valores booleanos y uuid correctos, y llaves foráneas a otro
  esquema.
- Corregido: los túneles SSH ignoraban el host y el puerto de la base escritos en el
  formulario y siempre iban a `127.0.0.1` en el servidor SSH. Si una conexión SSH
  anterior muestra otra dirección, edítala y escribe la que ve el servidor SSH.
- Los modelos de IA locales (Ollama y servidores compatibles en tu red) ahora tienen 10
  minutos para responder, en lugar de 45 segundos: suficiente sin tarjeta gráfica.
- Túneles SSH: la primera conexión a un servidor desconocido muestra la huella
  de su clave, y **Confiar y conectar** la guarda en `known_hosts`. Ya no hace
  falta ejecutar antes `ssh` en una terminal. Una clave que cambió se sigue
  rechazando.
- Los túneles SSH se reabren solos cuando se corta la conexión (red caída, equipo
  suspendido, servidor SSH reiniciado). La barra de estado lo muestra y las sentencias
  nuevas lo esperan. PyroStudio nunca repite una sentencia por su cuenta: una escritura
  en curso se informa como «puede haberse aplicado o no» y, si había una transacción
  manual abierta, un aviso dice qué pestaña la perdió y cuántas sentencias no se
  guardaron.
- Las conexiones de solo lectura por túnel HTTP ahora también las hacen cumplir
  los scripts de MySQL y SQLite. Sube a tu servidor los nuevos
  `pyro_tunnel.php` y `pyro_tunnel_sqlite.php` para tenerlo.
- Corregido: exportar a Excel o CSV una tabla sin llave primaria fallaba en PostgreSQL, SQL
  Server, Oracle, Firebird y SQLite.
- Corregido, importar y exportar Excel: las fechas y las celdas de sí/no vacías podían llegar
  mal o ser rechazadas.
- Corregido: una conversión como `precio::INTEGER` se tomaba por una variable y el editor pedía
  su valor.
- Corregido: el diseñador de esquemas no dejaba espacio para el nombre de las columnas, y las
  listas del asistente de transferencia tapaban el nombre de las tablas.
- Los seis scripts del túnel son idénticos en `cgarciagl/Tunel-For-Python`.

## Oracle

- Conexión a Oracle 12.2 o superior (probado con 21c XE y 23ai Free), directa,
  por SSH (sin Oracle Instant Client) o mediante el túnel HTTP
  `pyro_tunnel_oci.php` (`oci8`).
- Explorador, editor de SQL y PL/SQL (separadores `/`, `DBMS_OUTPUT`), edición
  en la rejilla (`ROWID` en tablas sin clave), diseñador de esquemas, índices,
  `EXPLAIN PLAN` jerárquico + `/*+ GATHER_PLAN_STATISTICS */` (con `ROLLBACK`),
  comparación de esquemas, asesor de índices, datos de prueba, diagrama ER,
  asistente de IA y datasets de Ragnos.
- Herramientas de servidor con detección de permisos: dashboard y monitor de
  salud (`V$SYSSTAT`, `V$SGA`, `DBA_TABLESPACE_USAGE_METRICS`), lista de
  procesos (`V$SESSION` + `ALTER SYSTEM`), consultas lentas (`V$SQL`),
  inspector de bloqueos (`V$LOCK` + `V$TRANSACTION`), rutinas y paquetes,
  secuencias nativas, mantenimiento (`DBMS_STATS`, `REBUILD`, `SHRINK SPACE`),
  particiones nativas y usuarios/roles.
- Volcado `.sql` y restauración de un esquema (o de algunas tablas) sin el
  nombre del esquema, que también leen SQL*Plus y SQLcl; transferencias y
  comparación de datos con los demás motores (los nombres
  en MAYÚSCULAS de Oracle llegan en minúsculas, y al revés); importación de
  Excel/CSV a tablas nuevas de Oracle.
- Demo con Docker en `docs/demo/oracle/`.

## SQL Server

- Conexión a SQL Server 2017 a 2025 (probado con 2022), directa con TLS, por SSH
  o mediante el túnel HTTP `pyro_tunnel_mssql.php` (`pdo_sqlsrv` con Microsoft
  ODBC Driver 18). Las conexiones directas y por SSH no necesitan driver ODBC.
- Explorador con selector de base de datos, editor de T-SQL (lotes `GO`,
  mensajes de `PRINT`, cancelación), edición en la rejilla (una fila a la vez en
  tablas sin clave), diseñador de esquemas con columnas `IDENTITY` y
  comentarios, índices, plan estimado y "Ejecutar con ANALYZE" (se revierte),
  comparación de esquemas, asesor de índices y datasets de Ragnos.
- Volcado `.sql` y restauración, transferencias con los demás motores, e
  importación y exportación de Excel/CSV.
- Herramientas de servidor, según los permisos del login: panel, monitor de
  salud, lista de procesos, inspector de bloqueos, consultas lentas, rutinas,
  secuencias, mantenimiento de tablas, y usuarios y roles.
- Demo con Docker en `docs/demo/sqlserver/`.

## Firebird

- Conexión a Firebird 4.0 y 5.0 (dialecto SQL 3), directa con WireCrypt, por SSH
  o mediante el túnel HTTP `pyro_tunnel_fb.php` (`pdo_firebird`). Las conexiones
  directas y por SSH no necesitan `fbclient`.
- Explorador, editor de SQL y PSQL, edición en la rejilla, diseñador de
  esquemas, índices, comentarios y el plan de ejecución nativo, que nunca
  ejecuta la sentencia.
- Respaldo y restauración con `gbak`, transferencias con los demás motores, e
  importación y exportación de Excel/CSV.
- Rutinas, triggers, generadores, panel, monitor de salud, lista de procesos,
  inspector de bloqueos y consultas lentas (tablas `MON$`), mantenimiento de
  tablas, y usuarios y roles.
- Demo con Docker en `docs/demo/firebird/`.

## DuckDB

- Abre o crea archivos `.duckdb` como una conexión más, sin instalar nada (DuckDB 2.0.1 viene
  dentro de la app). [Análisis local](#análisis-local-sql-sobre-tus-archivos-y-tus-tablas) es un
  lugar para explorar; esto trabaja sobre el archivo mismo, con todas estas herramientas.
- Explorador con esquemas, tablas, vistas, secuencias y triggers; editor con la sintaxis de
  DuckDB, edición en la rejilla y errores explicados con palabras sencillas.
- Las listas, estructuras y mapas se ven y se editan como texto, y se conservan en los
  respaldos.
- Crea y modifica tablas, índices y relaciones. DuckDB no puede alterar una tabla a la que
  otras apuntan: PyroStudio las reconstruye en una sola transacción y antes muestra el SQL.
- Respalda en un archivo `.sql` que se restaura en cualquier esquema, o copia el archivo
  completo. Transferencias con los demás motores, importación y exportación de Excel/CSV,
  comparación de datos, diagrama ER, datos de prueba, exportación anonimizada y plan visual.
- DuckDB solo deja que un programa a la vez escriba en un archivo. Si otro lo tiene abierto,
  como un cuaderno de Python, PyroStudio lo dice y explica qué hacer.
- Límites que pone DuckDB: las relaciones no tienen acciones en cascada, y en una fila a la que
  otras tablas apuntan no se pueden cambiar las listas ni las columnas únicas. No hay usuarios,
  rutinas ni respaldos programados, y los archivos se abren en tu computadora, no por túnel.

## Planeado después de la 2.0

- Particiones de PostgreSQL.
- Conexiones directas TLS (TCPS) para Oracle.
- Respaldos por directorio y binlog para PostgreSQL.
- Volcados `.sql` y comparación de esquemas para Firebird.
