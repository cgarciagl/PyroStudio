# PyroStudio 2.0 — borrador de notas de versión

> Borrador: la versión todavía no se publica ni se sube el número de versión.
> Se revisa antes de crear el tag.

## Novedad principal: PostgreSQL

PyroStudio 2.0 agrega PostgreSQL (13 o superior; probado con 16 y 17) como
tercer motor, junto a MariaDB/MySQL y SQLite.

- **Conexión** directa, por SSH o con el nuevo túnel HTTP
  `tunnel/pyro_tunnel_pgsql.php` (extensión `pgsql` de PHP, misma seguridad
  que el túnel de MySQL). El perfil elige la base; el explorador muestra sus
  esquemas.
- **Datos:** rejilla con edición (tablas sin PK acotadas por `ctid`), tipos de
  PostgreSQL (arrays, json/jsonb, uuid, bytea, intervalos), importación y
  exportación a Excel.
- **Esquema:** diseñador con migraciones en una transacción, comentarios,
  índices, claves foráneas, vistas, funciones, procedimientos, triggers y
  secuencias.
- **Respaldo y migración:** volcado `.sql` que se restaura sin superusuario
  en cualquier esquema, transferencia entre PostgreSQL, MariaDB/MySQL y
  SQLite, comparación de esquemas con scripts en sintaxis de PostgreSQL.
- **Diagnóstico:** dashboard, monitor de salud, lista de procesos,
  consultas lentas (`pg_stat_statements`), EXPLAIN visual y `EXPLAIN ANALYZE` (corre en una
  transacción que se revierte, así que no deja cambios), inspector de
  bloqueos, asesor de índices y mantenimiento (VACUUM, ANALYZE, REINDEX).
- **Seguridad:** roles y privilegios (atributos, esquemas, tablas,
  membresías) aplicados en una transacción; las conexiones de solo lectura
  también las bloquea el servidor (`default_transaction_read_only`).
- **IA:** el asistente, el agente y los reportes escriben y analizan SQL de
  PostgreSQL.
- **Diagrama ER:** muestra también las claves foráneas que apuntan a tablas de
  otro esquema.

## Otras mejoras

- Explorador: crear y borrar esquemas en PostgreSQL; en MariaDB/MySQL se suma
  «Borrar base de datos». Ambos piden confirmación.
- Rejilla: las columnas enum (PostgreSQL y MariaDB/MySQL) se editan con una
  lista de sus valores.
- Demo con Docker en `docs/demo/postgres/` (PostgreSQL 17 con una tienda en dos
  esquemas) y capturas de PostgreSQL en el README.
- Diagnósticos del plan EXPLAIN en el idioma de la interfaz; la barra de estado
  muestra solo la versión corta de PostgreSQL.
- Comparación de esquemas: las claves foráneas de tablas nuevas se crean al
  final del script, cuando ya existen las tablas a las que apuntan (también en
  MariaDB/MySQL).
- Editor de consultas: botón «Ejecutar con ANALYZE» en la pestaña del plan,
  con filas estimadas frente a reales por nodo (también en MariaDB, donde pide
  confirmación si la sentencia cambia datos).
- Diseñador de esquemas: conserva las claves foráneas que apuntan a otro
  esquema al modificar la tabla.
- Datos de prueba: valores booleanos y uuid correctos, y claves foráneas hacia
  otro esquema.
- Los tres scripts del túnel quedan idénticos en `cgarciagl/Tunel-For-Python`.

## Pendiente para después de 2.0

- Particiones en PostgreSQL.
- Respaldos por directorio, binlog y programados para PostgreSQL.
