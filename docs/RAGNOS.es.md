# Generar datasets de Ragnos desde PyroStudio

*[Read in English](RAGNOS.md)*

[Ragnos](https://github.com/cgarciagl/Ragnos) es un framework CRUD declarativo
sobre CodeIgniter 4. Desde PyroStudio 2.0, un clic derecho sobre cualquier tabla
abre **Generar dataset Ragnos**: PyroStudio lee la tabla y escribe una **spec de
dataset** (un archivo JSON, formato v1). Ragnos convierte ese archivo en el
controlador con `php spark ragnos:make --from-spec=archivo.json`.

PyroStudio no escribe PHP, así que el código generado siempre sigue las
convenciones de la versión de Ragnos instalada en tu proyecto.

```mermaid
flowchart LR
    T[(Tabla<br/>MariaDB · MySQL · PostgreSQL · SQL Server · Oracle · Firebird)] -->|clic derecho| D[Generar dataset Ragnos<br/>campos, grilla, permisos, menú]
    D -->|validada contra el<br/>JSON Schema de Ragnos| J[productos.json]
    J -->|php spark ragnos:make --from-spec| C[app/Controllers/Tienda/Productos.php]
    J -.->|opcional: menú| M[app/Config/RagnosMenu.php]
    C --> R[Dataset en Ragnos]
```

| | |
|---|---|
| **Motores** | MariaDB/MySQL, PostgreSQL, SQL Server, Oracle y Firebird; también funciona con SQLite. Los nombres y tipos de Oracle se leen como los lee Ragnos: `NUMBER(1)` es un interruptor, `NUMBER(p)` un entero, `CLOB` un área de texto, y los nombres en mayúsculas sin comillas pasan a minúsculas. Ver también [SQL Server](#sql-server) y [Firebird](#firebird). Conexión directa, SSH y túnel HTTP. |
| **Formato** | [Spec de dataset de Ragnos v1](https://github.com/cgarciagl/Ragnos/blob/main/docs/spec/dataset-spec.md) ([JSON Schema](https://github.com/cgarciagl/Ragnos/blob/main/docs/spec/ragnos-dataset-spec-1.schema.json)) |
| **Requiere** | Ragnos 2.0 o posterior para `ragnos:make --from-spec` |
| **Privacidad** | La spec nunca lleva datos de conexión (host, usuario, contraseña, túnel) |

## Paso a paso

1. En el explorador (o en el explorador de objetos), clic derecho sobre una tabla
   → **Generar dataset Ragnos...**

   <img src="screenshots/ragnos-menu.png" alt="Menú contextual de tabla con Generar dataset Ragnos" width="720" />

2. El diálogo se abre prellenado con el esquema de la tabla. Ajusta lo que
   necesites:
   - **Dataset:** ruta del controlador (sugerencia: el nombre de la tabla con una
     sola mayúscula, p. ej. `product_lines` → `Productlines`, porque la URL va en
     minúsculas; usa `/` para carpetas
     como `Tienda/Productos`), título, clave primaria y si es autoincremental.
   - **Campos del formulario:** qué columnas entran y la etiqueta, el tipo y las
     reglas de CodeIgniter 4 de cada una. Las llaves foráneas se vuelven una
     *búsqueda* (search): puedes indicar el controlador del dataset referido
     (p. ej. `Tienda/Lineas`); si lo dejas vacío, Ragnos busca uno.
   - **Columnas de la grilla** y su orden (la primera es la descripción del
     registro), **orden inicial**, **permisos** (insertar, editar, borrar,
     importar, grupos) y una **entrada de menú** opcional (título, ícono `bi-*`,
     desplegable).

   <img src="screenshots/ragnos-dataset.png" alt="Diálogo Generar dataset Ragnos" width="900" />

3. La spec se valida contra el schema de Ragnos con cada cambio. Cada problema
   aparece con su ruta (`controller`, `fields[3].type`...) y no se puede guardar
   ni copiar hasta que sea válida.

   <img src="screenshots/ragnos-validacion.png" alt="Errores de validación con su ruta JSON" width="900" />

4. **Guardar .json** o **Copiar JSON**, y ejecuta en la carpeta de tu proyecto
   Ragnos el comando que muestra el diálogo:

   ```bash
   php spark ragnos:make --from-spec=productos.json             # crea el controlador (y la entrada de menú)
   php spark ragnos:make --from-spec=productos.json --dry-run   # valida y muestra el PHP sin escribir nada
   ```

5. Opcional: elige en el diálogo la carpeta de tu proyecto Ragnos (la que tiene
   `spark`). **Vista previa** ejecuta el comando con `--dry-run` y muestra el
   PHP; **Crear** lo ejecuta de verdad. La salida del comando se muestra tal cual.
   Hace falta PHP instalado; si no está en el `PATH`, puedes indicar su
   ejecutable.

El dataset generado, funcionando en la demo de Ragnos (classicmodels):

<img src="screenshots/ragnos-resultado.png" alt="El dataset Productos generado, funcionando en Ragnos" width="900" />

## Cómo se traduce una columna

PyroStudio sigue la tabla de la guía ("Cómo traducir una columna") y el propio
`ragnos:make`, así que una spec generada aquí da el mismo resultado que Ragnos
leyendo la tabla:

| Columna | `type` | `rules` |
|---|---|---|
| NOT NULL / NULL | | empieza con `required` / `permit_empty` |
| `varchar(n)`, `char(n)` | `text` (se omite, es el valor por defecto) | `…\|max_length[n]` |
| `int`, `smallint`, `mediumint`, `bigint` | `number` | `…\|integer` |
| `decimal`, `numeric`, `float`, `double` | `money` | `…\|decimal` |
| `tinyint(1)`, `boolean` | `switch` | `permit_empty` |
| `enum(...)` (MariaDB/MySQL) y tipos enum (PostgreSQL) | `dropdown` + `options` | `…\|in_list[a,b]` |
| `date` / `datetime`, `timestamp` | `date` / `datetime` | |
| `text`, `mediumtext`, `longtext` | `textarea` | |
| nombre con `image` o `foto` | `imageupload` | `permit_empty` |
| llave foránea de una columna | sin `type` + `search` | solo `required`/`permit_empty` |
| clave autoincremental | fuera de `fields` | |

- **Etiquetas:** del comentario de la columna; si no hay, el nombre con `_`
  cambiado por espacios y la primera letra en mayúscula.
- **Valores por defecto:** solo cuando el default de la columna es un literal
  (`0`, `'abc'`, `true`); expresiones como `CURRENT_TIMESTAMP` se dejan a la base.
- **Claves compuestas:** Ragnos usa una columna; PyroStudio elige una clave única
  de una sola columna si la hay (si no, la primera columna de la clave) y avisa.
- **Tablas sin clave:** PyroStudio propone `id` (como Ragnos) y pide elegir la
  columna.
- **Listas a mano:** una columna que no es enum (p. ej. `productScale`,
  `varchar(10)`) sale como `text`. Para ofrecer una lista, cambia su tipo a
  `dropdown` en el diálogo y escribe las reglas (`in_list[...]`); es lo que hace
  `productos.json` de Ragnos.
- Un `tinyint` que no sea `tinyint(1)` queda como `text`, igual que en `ragnos:make`.

### SQL Server

| Columna | `type` |
|---|---|
| `bit` | `switch` |
| `nvarchar(n)`, `varchar(n)`, `uniqueidentifier` | `text` |
| `nvarchar(max)`, `varchar(max)`, `ntext` | `textarea` |
| `datetime`, `datetime2`, `smalldatetime`, `datetimeoffset` | `datetime` |
| `money`, `smallmoney` | `money` |
| columnas calculadas y `rowversion` | fuera de `fields`: las escribe el servidor |

- Una tabla fuera de `dbo` se escribe con su esquema (`"table": "ventas.facturas"`),
  igual que una llave foránea que apunte a una de ellas.

### Firebird

- Los nombres en mayúsculas sin comillas pasan a minúsculas, como en Oracle.
- `BOOLEAN` y `SMALLINT CHECK (col IN (0, 1))` son un `switch`; los `BLOB` de texto
  y binarios, un `textarea`; `DECFLOAT` es `money` e `INT128`, `number`.
- Una clave `IDENTITY`, o llenada por un trigger `BEFORE INSERT` con generador, es
  autoincremental. Las columnas `COMPUTED BY` quedan fuera de `fields`.

## Ejemplo

`products` de classicmodels, después de poner en el diálogo el controlador, las
etiquetas, la grilla, el orden, importar y el menú (equivalente a
[`ejemplos/productos.json`](https://github.com/cgarciagl/Ragnos/blob/main/docs/spec/ejemplos/productos.json)
de Ragnos): ver el JSON completo en la [versión en inglés](RAGNOS.md#example).

## Para colaboradores

- Rust: `src-tauri/src/db/ragnos/` (borrador, validación, `ragnos:make`). El
  schema y el ejemplo se copian tal cual de Ragnos (el commit está anotado en
  `mod.rs`); hay que actualizarlos cuando Ragnos cambie el formato.
- Frontend: `src/components/RagnosDatasetModal.tsx` y `src/utils/ragnosSpec.ts`.
- Pruebas: `cargo test db::ragnos` (unitarias) y con bases reales
  `PYRO_TEST_MYSQL_URL=mysql://root:pass@127.0.0.1:3306 cargo test db::mysql` y
  `PYRO_TEST_PG_URL=postgres://postgres:pass@localhost/postgres cargo test db::postgres`; en SQL Server,
  `PYRO_TEST_MSSQL_HOST=127.0.0.1 PYRO_TEST_MSSQL_PASS=... cargo test ragnos_specs_from_sqlserver -- --ignored`.
- Un cambio de formato va primero en Ragnos. Las claves `x-` son solo para datos
  que Ragnos puede ignorar.
