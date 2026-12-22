# Generate Ragnos datasets from PyroStudio

*[Leer en español](RAGNOS.es.md)*

[Ragnos](https://github.com/cgarciagl/Ragnos) is a declarative CRUD framework on
CodeIgniter 4. Since PyroStudio 2.0, a right click on any table opens
**Generate Ragnos dataset**: PyroStudio reads the table and writes a **dataset
spec** (a JSON file, format v1). Ragnos turns that file into the controller with
`php spark ragnos:make --from-spec=file.json`.

PyroStudio never writes PHP, so the generated code always follows the conventions
of the Ragnos version installed in your project.

```mermaid
flowchart LR
    T[(Table<br/>MariaDB · MySQL · PostgreSQL · SQL Server · Oracle · Firebird)] -->|right click| D[Generate Ragnos dataset<br/>edit fields, grid, permissions, menu]
    D -->|validated against<br/>Ragnos' JSON Schema| J[productos.json]
    J -->|php spark ragnos:make --from-spec| C[app/Controllers/Tienda/Productos.php]
    J -.->|optional: menu| M[app/Config/RagnosMenu.php]
    C --> R[Dataset in Ragnos]
```

| | |
|---|---|
| **Engines** | MariaDB/MySQL, PostgreSQL, SQL Server, Oracle and Firebird; SQLite works too. Oracle names and types are read as Ragnos reads them: `NUMBER(1)` is a switch, `NUMBER(p)` an integer, `CLOB` a textarea, and unquoted uppercase names become lowercase. See also [SQL Server](#sql-server) and [Firebird](#firebird). Direct, SSH and HTTP tunnel connections. |
| **Format** | [Ragnos dataset spec v1](https://github.com/cgarciagl/Ragnos/blob/main/docs/spec/dataset-spec.md) ([JSON Schema](https://github.com/cgarciagl/Ragnos/blob/main/docs/spec/ragnos-dataset-spec-1.schema.json)) |
| **Needs** | Ragnos 2.0 or later for `ragnos:make --from-spec` |
| **Privacy** | The spec never contains connection data (host, user, password, tunnel) |

## Step by step

1. In the explorer (or the object browser), right-click a table and choose
   **Generate Ragnos dataset...**

   <img src="screenshots/en/ragnos-menu.png" alt="Table context menu with Generate Ragnos dataset" width="720" />

2. The dialog opens prefilled from the table's schema. Adjust what you need:
   - **Dataset:** controller path (suggested: the table name with a single capital, e.g.
     `product_lines` → `Productlines`, because the URL is lowercase; use `/` for folders such as
     `Tienda/Productos`), title, primary key and whether it is auto-increment.
   - **Form fields:** which columns go in, and each one's label, type and
     CodeIgniter 4 rules. Foreign keys become a *search*: you can name the
     controller of the referenced dataset (e.g. `Tienda/Lineas`); left empty,
     Ragnos looks for one.
   - **Grid columns** and their order (the first one is the record's
     description), **initial sorting**, **permissions** (insert, edit, delete,
     import, groups) and an optional **menu entry** (title, `bi-*` icon,
     dropdown).

   <img src="screenshots/en/ragnos-dataset.png" alt="Generate Ragnos dataset dialog" width="900" />

3. The spec is validated against Ragnos' schema on every change. Each problem is
   listed with its path (`controller`, `fields[3].type`...) and nothing can be
   saved or copied until the spec is valid.

   <img src="screenshots/en/ragnos-validacion.png" alt="Validation errors with their JSON path" width="900" />

4. **Save .json** or **Copy JSON**, then run the command the dialog shows in your
   Ragnos project folder:

   ```bash
   php spark ragnos:make --from-spec=productos.json             # creates the controller (and the menu entry)
   php spark ragnos:make --from-spec=productos.json --dry-run   # validates and prints the PHP without writing
   ```

5. Optional: choose your Ragnos project folder (the one with `spark`) in the
   dialog. **Preview** runs the command with `--dry-run` and shows the PHP;
   **Create** runs it for real. The command's output is shown as is. PHP must be
   installed; you can point to its executable if it is not on the `PATH`.

The generated dataset in the Ragnos demo (classicmodels):

<img src="screenshots/ragnos-resultado.png" alt="The generated Productos dataset running in Ragnos" width="900" />

## How a column is translated

PyroStudio follows the guide's table ("Cómo traducir una columna") and Ragnos'
own `ragnos:make`, so a spec drafted here gives the same result as Ragnos reading
the table:

| Column | `type` | `rules` |
|---|---|---|
| NOT NULL / NULL | | starts with `required` / `permit_empty` |
| `varchar(n)`, `char(n)` | `text` (omitted, it is the default) | `…\|max_length[n]` |
| `int`, `smallint`, `mediumint`, `bigint` | `number` | `…\|integer` |
| `decimal`, `numeric`, `float`, `double` | `money` | `…\|decimal` |
| `tinyint(1)`, `boolean` | `switch` | `permit_empty` |
| `enum(...)` (MariaDB/MySQL) and enum types (PostgreSQL) | `dropdown` + `options` | `…\|in_list[a,b]` |
| `date` / `datetime`, `timestamp` | `date` / `datetime` | |
| `text`, `mediumtext`, `longtext` | `textarea` | |
| name containing `image` or `foto` | `imageupload` | `permit_empty` |
| single-column foreign key | no `type` + `search` | only `required`/`permit_empty` |
| auto-increment key | left out of `fields` | |

- **Labels** come from the column comment; without one, the name with `_` turned
  into spaces and a capital first letter.
- **Defaults** are written only when the column default is a plain literal
  (`0`, `'abc'`, `true`); expressions such as `CURRENT_TIMESTAMP` are left to the
  database.
- **Composite keys:** Ragnos uses one column, so PyroStudio picks a single-column
  unique key if there is one (otherwise the first key column) and warns.
- **Tables without a key:** PyroStudio proposes `id` (like Ragnos) and asks you to
  choose the column.
- **Lists by hand:** a column that is not an enum (e.g. `productScale`,
  `varchar(10)`) comes out as `text`. To offer a list, change its type to
  `dropdown` in the dialog and write the rules (`in_list[...]`); Ragnos'
  `productos.json` does exactly that.
- `tinyint` other than `tinyint(1)` stays `text`, the same as `ragnos:make`.

### SQL Server

| Column | `type` |
|---|---|
| `bit` | `switch` |
| `nvarchar(n)`, `varchar(n)`, `uniqueidentifier` | `text` |
| `nvarchar(max)`, `varchar(max)`, `ntext` | `textarea` |
| `datetime`, `datetime2`, `smalldatetime`, `datetimeoffset` | `datetime` |
| `money`, `smallmoney` | `money` |
| computed columns and `rowversion` | left out of `fields`: the server writes them |

- A table outside `dbo` is written with its schema (`"table": "sales.invoices"`),
  and so is a foreign key that points to one.

### Firebird

- Unquoted uppercase names become lowercase, as in Oracle.
- `BOOLEAN` and `SMALLINT CHECK (col IN (0, 1))` are a `switch`; text and binary
  `BLOB`s a `textarea`; `DECFLOAT` is `money` and `INT128` a `number`.
- A key filled by `IDENTITY`, or by a `BEFORE INSERT` trigger with a generator, is
  auto-increment. `COMPUTED BY` columns are left out of `fields`.

## Example

`products` from classicmodels, after setting the controller, labels, grid,
sorting, import and menu in the dialog (equivalent to Ragnos'
[`ejemplos/productos.json`](https://github.com/cgarciagl/Ragnos/blob/main/docs/spec/ejemplos/productos.json)):

```json
{
  "$schema": "https://raw.githubusercontent.com/cgarciagl/Ragnos/main/docs/spec/ragnos-dataset-spec-1.schema.json",
  "ragnosSpec": 1,
  "generator": { "name": "PyroStudio", "version": "2.0.0" },
  "controller": "Tienda/Productos",
  "title": "Productos",
  "table": "products",
  "primaryKey": { "name": "productCode", "autoIncrement": false },
  "fields": [
    { "name": "productCode", "label": "Código", "rules": "required|max_length[15]" },
    { "name": "productName", "label": "Nombre", "rules": "required|max_length[70]" },
    { "name": "productLine", "label": "Línea", "rules": "required", "search": { "table": "productlines", "controller": "Tienda/Lineas" } },
    { "name": "productScale", "label": "Escala", "rules": "required|max_length[10]" },
    { "name": "productVendor", "label": "Proveedor", "rules": "required|max_length[50]" },
    { "name": "productDescription", "label": "Descripción", "type": "textarea", "rules": "required" },
    { "name": "quantityInStock", "label": "Cantidad en stock", "type": "number", "rules": "required|integer" },
    { "name": "buyPrice", "label": "Precio de compra", "type": "money", "rules": "required|decimal" },
    { "name": "MSRP", "label": "Precio de venta sugerido", "type": "money", "rules": "required|decimal" }
  ],
  "grid": ["productName", "productCode", "productLine", "quantityInStock", "MSRP"],
  "sorting": { "field": "productName", "direction": "asc" },
  "access": { "canImport": true },
  "menu": { "title": "Productos", "icon": "bi-box-seam", "parent": "Tienda" }
}
```

## For contributors

- Rust: `src-tauri/src/db/ragnos/` (draft, validation, `ragnos:make`). The schema
  and the example are copied verbatim from Ragnos (commit noted in `mod.rs`);
  update them when Ragnos changes the format.
- Frontend: `src/components/RagnosDatasetModal.tsx` and `src/utils/ragnosSpec.ts`.
- Tests: `cargo test db::ragnos` (unit), plus real databases with
  `PYRO_TEST_MYSQL_URL=mysql://root:pass@127.0.0.1:3306 cargo test db::mysql` and
  `PYRO_TEST_PG_URL=postgres://postgres:pass@localhost/postgres cargo test db::postgres`; for SQL Server,
  `PYRO_TEST_MSSQL_HOST=127.0.0.1 PYRO_TEST_MSSQL_PASS=... cargo test ragnos_specs_from_sqlserver -- --ignored`.
- A change to the format belongs in Ragnos first. `x-` keys are only for data that
  Ragnos may ignore.
