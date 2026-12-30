# PyroStudio 2.0 — release notes

## Headline feature: PostgreSQL

PyroStudio 2.0 adds PostgreSQL (13 or later; tested with 16 and 17), alongside
MariaDB/MySQL and SQLite. [Oracle](#oracle), [SQL Server](#sql-server),
[Firebird](#firebird) and [DuckDB](#duckdb) also arrive in this version.

- **Connection:** direct, over SSH, or through the new HTTP tunnel
  `tunnel/pyro_tunnel_pgsql.php` (PHP `pgsql` extension, same security as the
  MySQL tunnel). The profile picks the database; the explorer shows its
  schemas.
- **Data:** editable grid (tables without a PK are targeted by `ctid`),
  PostgreSQL types (arrays, json/jsonb, uuid, bytea, intervals), Excel import
  and export.
- **Schema:** designer with migrations in a single transaction, comments,
  indexes, foreign keys, views, functions, procedures, triggers and sequences.
- **Backup and migration:** `.sql` dump that restores without superuser into
  any schema, on demand or on a schedule (hourly to weekly, with retention,
  while the app is open and connected to that database), transfers with the other
  engines, schema comparison with scripts in PostgreSQL syntax.
- **Diagnostics:** dashboard, health monitor, process list, slow queries
  (`pg_stat_statements`), visual EXPLAIN and `EXPLAIN ANALYZE` (runs inside a
  transaction that is rolled back, so it leaves no changes), lock inspector,
  index advisor and maintenance (VACUUM, ANALYZE, REINDEX).
- **Security:** roles and privileges (attributes, schemas, tables,
  memberships) applied in a transaction; read-only connections are also
  enforced by the server (`default_transaction_read_only`).
- **AI:** the assistant, the agent and the reports write and analyze
  PostgreSQL SQL.
- **ER diagram:** also shows foreign keys that point to tables in another
  schema.

## Generate Ragnos datasets

PyroStudio 2.0 ships together with **Ragnos 2.0**
([Ragnos releases](https://github.com/cgarciagl/Ragnos/releases)), the declarative CRUD framework
on CodeIgniter 4 by the same author.

- Right-click a table → **Generate Ragnos dataset**: PyroStudio reads the table
  (MariaDB/MySQL, PostgreSQL, SQL Server, Oracle, Firebird, or SQLite) and writes a Ragnos
  **dataset spec** (JSON, format v1). Ragnos turns it into the controller with
  `php spark ragnos:make --from-spec=file.json`. PyroStudio never writes PHP, so
  the code always follows the installed Ragnos version.
- Prefilled from the schema: required/optional, `max_length`, integers,
  decimals, booleans as switches, enums as dropdowns with `in_list`, dates,
  text areas, foreign keys as searches, the auto-increment key out of the form,
  labels from column comments.
- Editable before saving: controller path, title, key, fields (label, type,
  rules), grid columns and order, initial sorting, permissions, menu entry and
  the controller of each search.
- Validated against Ragnos' JSON Schema on every change, with each error and its
  path (`fields[3].type`); an invalid spec is never saved.
- Save the `.json`, copy it, or copy the ready-to-paste command. With the Ragnos
  project folder chosen, **Preview** (`--dry-run`) and **Create** run it and
  show its output.
- No connection data (host, user, password, tunnel) is ever written to a spec.
- Guide: [docs/RAGNOS.md](https://github.com/cgarciagl/PyroStudio/blob/main/docs/RAGNOS.md).

## Explore your data: profile, charts, pivot table and Python

- **Profile**, a new tab in every table and query result: for each column, its
  distribution, nulls, distinct values, range, quartiles, outliers and most
  frequent values. Clicking a bar, a value or *Show those rows* filters the grid
  of the table.
- **Histogram, scatter and violin charts**, from the new **Chart** tab of a table,
  from a query result, or with **Chart this column** in the header menu of the grid.
  The chart is ready without configuring anything: one number draws its histogram, two
  numbers a scatter plot with its correlation, and a number with a label a violin per
  label. Outliers can be hidden, and histograms can be split by another column.
- **From a point to its record:** on a scatter plot, the mouse shows the primary key and
  the values of a point, and a click opens that record in **Data**. Without a primary key
  it filters the rows with the same values; in a query it goes to the row in **Results**.
- **Over time:** choose a date and a value to see them per day, week, month, quarter or
  year. The server adds up every row of the table, so the totals are exact; Cancel stops it.
- **Correlations:** a map of the numeric columns that move together. Clicking a cell opens
  the scatter plot of that pair.
- **Copy or save any chart** as a PNG image.
- **Pivot table**, a new tab in every table and query result: drag columns to **Rows**,
  **Columns** and **Values**, as in Excel, without writing SQL. Sum, average, count,
  minimum or maximum; dates by year, quarter, month, day or day of the week; subtotals
  that collapse, and sorting by any column. Clicking a figure shows the rows behind it.
  Copy it, or save it to Excel, CSV or Parquet.
- On a table, the server adds up **every** row, and changing from sum to average or
  swapping the table does not read it again. On a query it uses the rows loaded in the
  result. The limit is 50,000 combinations (4,999 through the HTTP tunnel).
- **Explain with AI** reads the profile and points out what is odd and what to check. It
  shows the exact text before sending it: totals and shares per column, without rows,
  minimum or maximum values, or values of columns that look personal.
- **Fast on big tables:** the profile and the charts read a sample of up to 50,000 rows
  taken from the whole table, and say so. **Analyze the whole table** reads every row,
  with progress and Cancel. On a
  10-million-row table in a local MariaDB or PostgreSQL, the profile took 0.6 s and each
  chart about 1 s; the whole table, 44 to 52 s; a notebook with
  all its rows, about 1 minute (245 MB); its totals over time, 4 to 6 s.
- **Open in Python**, for tables and query results: creates a Jupyter notebook with the
  data ready in pandas, in a compressed CSV next to it, and an optional first analysis.
  Connections through the HTTP tunnel can read live data instead, with
  [`tunnel_db`](https://github.com/cgarciagl/Tunel-For-Python). Personal data can be
  masked before it is written, choosing the columns, also in queries, and the notebook never holds passwords or tokens.
  PyroStudio does not need Python; opening the notebook needs Python with Jupyter.
- Works on every engine, over direct connections, SSH and the HTTP tunnel.

## Local analysis: SQL over your files and your tables

A new **Local analysis** tab, built on [DuckDB](https://duckdb.org), which comes inside the
app: there is nothing to install, and it works without a connection.

- **Query CSV, TSV, Parquet and JSON files with SQL**, also compressed with gzip. Files are
  read in place and never changed. Codes with leading zeros, such as postal codes, stay as
  text, amounts are added exactly, and CSV files saved by Excel on Windows keep their accents.
- **Join them with your tables:** **Bring to local analysis** in the menu of a table, or in a
  query result, copies the rows to your computer. Choose the columns and a condition to bring
  only what you need. It works on every engine, over direct connections, SSH and the HTTP
  tunnel, and tables from different servers can be joined with each other.
- **Local copies:** save everything in a single `.duckdb` file to go on without a connection,
  on this computer or another one. Each table remembers where it came from and when, and is
  brought again with **Refresh data**. The copy holds the data and the names of the
  connections, never hosts, users or passwords. It is not encrypted: treat it like any
  other export.
- **Results** have the same grid, profile, charts and pivot table as the rest of the app, and
  are exported whole to Parquet or CSV.
- **Parquet in every export:** tables and query results can also be saved as Parquet, with
  their column types, next to Excel and CSV.
- SQL written there cannot reach other files, the network or your servers.

## Queries from your browser

- The **[PyroStudio Bridge](https://github.com/cgarciagl/pyrostudio-bridge)** extension for Chrome and Edge sends the
  SQL you select on a page to PyroStudio, which starts if it is closed. The query opens in
  a tab and never runs on its own.
- Off until you turn on *Settings > SQL editor > Receive queries from the browser*. Only
  that extension and the one for Ragnos can send queries; web pages cannot.

## Interface languages: Portuguese, and English everywhere

- **Português (Brasil):** new interface language, next to Spanish and English.
  Pick it in the onboarding or in Settings; the AI assistant, the agent and the
  reports answer in Portuguese too.
- **Backend messages follow the interface language:** errors, warnings,
  progress, reports and dialog titles produced by the Rust core (connections,
  backups, transfers, Excel, schema designer, every engine) are translated, and
  switching the language applies to the next message without restarting.
- **Built-in content in your language:** factory saved queries, default
  snippets, the names proposed for new tables, columns, views, routines and
  triggers, and the routine and trigger templates.
- **First start in your language:** with no language chosen yet, PyroStudio
  opens in Spanish or Portuguese when that is the operating system language
  (any region), and in English otherwise. The language is read from the
  operating system itself, since webviews (macOS in particular) often report
  en-US. Once you pick a language, it is kept.
- Open tabs (dashboards, health, queries…) switch language with the interface;
  tabs you renamed keep your name.
- Numbers and dates use the interface language instead of the system locale.
- Two automated checks keep it that way: `cargo test` and `pnpm test` fail when
  Spanish text is written directly in the code instead of the translation
  catalogs, and `scripts/e2e/i18n-e2e.mjs` walks the whole app in English or
  Portuguese on any engine and reports leftover text in another language.

## Connections and explorer

- Redesigned connection cards with the engine, address, environment and last use
  always in the same place. Recent ones come first, and the search also matches the
  engine.
- The connection form starts with the engine and fits without scrolling: tunnel,
  TLS, folder and read-only stay folded until needed. Escape closes it.
- The explorer has the connection and the database on top. Switching to another
  saved connection no longer goes through the home screen, and if the new one fails
  the current one stays open.
- Objects and tools are separate tabs, a single "New" menu creates everything, and
  filtering shows only the groups with matches. The tree works with the keyboard.
- Switching database keeps the open tabs; each tab shows its database when several
  are in use. In PostgreSQL and SQL Server each server database remembers its own.
- Fixed: connecting from a card ignored the SSH tunnel, TLS settings and Firebird
  role; the sequence menu used MariaDB syntax on other engines; a failed connection
  counted as recent.

## Clearer everyday screens

- The header has one search box (Ctrl+P) for tables, queries and actions, and no
  longer repeats what the explorer already shows. The table view keeps the name and its sections
  in one row, and the row count and page controls sit under the grid.
- SQL errors say what failed in plain words on the seven engines, mark the spot in the
  statement and suggest the name you probably meant, with a button that corrects it.
  The original server message is one click away.
- Open tabs: the active one is always in view, and a list shows them all when they
  don't fit.
- Dialogs that delete or discard start on **Cancel**, so Enter no longer confirms them.
- Buttons with text have enough contrast in both themes, and the Spanish texts use
  one tone throughout.
- Fixed: the total of a table could show the size of the page ("100 of 100 rows");
  the grid toolbar overlapped on windows narrower than 1280 px; a new table started
  with MariaDB types on other engines; the Import / Export menu ignored Escape; the
  button that inserts a record could not be read in the light theme.

## Settings, backups and database tools

- **Settings:** one section per topic and one search box that finds any setting or
  shortcut; settings can be changed right in the results. *Reset this section* lists what will change
  before doing it, and the grid settings show a preview. Unsaved changes to the AI or the
  environment variables are no longer lost: closing asks to save or discard them.
- **Back up and restore:** one side menu for backup, restore, scheduled backups, history
  and verification, with one setting per row. Rare options are under *Advanced options*, and the footer says what is
  still missing and which database will be created or overwritten.
- **Users:** each account opens where it has privileges, and every scope is summed up
  ("Read-only", "5 of 18 privileges").
- **Table structure:** the buttons to edit and drop a column are always in view.
- **Export to SQL** uses the same controls as the backup. Three checkboxes that did not
  change the file (foreign keys, transaction, multi-row inserts) are gone.
- **Create table:** wider fields, and the SQL is shown on request.
- **Diagnostics:** the tools share a one-line header, and Maintenance says in plain words
  what each action does.
- Fixed, folder backups (MariaDB/MySQL): creating one and verifying it from the app failed;
  triggers restored into another database still pointed at the original one; the check for
  incremental copies asked for `binlog_format = ROW`, the one format they cannot use. The
  option to restore up to an exact date, which always failed, was removed.
- Fixed, scheduled backups: a MariaDB/MySQL profile could run on a connection to another
  engine; the `.sql` format of a profile was ignored; a maximum age of 0 days now means no
  limit; deleting old copies could remove those of other databases, and now it never
  touches the ones created by hand either.

## Other improvements

- Editor: a `SELECT` without `LIMIT` on a huge table answers as soon as it has the 5,000
  rows it shows, instead of reading the rest. With 4 to 8 million rows it went from 9 to
  40 seconds to under half a second on MariaDB/MySQL, PostgreSQL and SQL Server.
- Explorer: create and drop schemas in PostgreSQL; MariaDB/MySQL gains
  "Drop database". Both ask for confirmation.
- Grid: enum columns (PostgreSQL and MariaDB/MySQL) are edited with a list of
  their values.
- Docker demo in `docs/demo/postgres/` (PostgreSQL 17 with a shop spread over
  two schemas) and PostgreSQL screenshots in the README.
- EXPLAIN plan diagnostics in the interface language; the status bar shows
  only the short PostgreSQL version.
- Schema comparison: foreign keys of new tables are created at the end of the
  script, once the tables they point to exist (also in MariaDB/MySQL).
- Query editor: "Run with ANALYZE" button in the plan tab, with estimated vs.
  actual rows per node (also in MariaDB, where it asks for confirmation if the
  statement changes data).
- Schema designer: keeps foreign keys that point to another schema when
  altering the table.
- Test data: correct boolean and uuid values, and foreign keys to another
  schema.
- Fixed: SSH tunnels ignored the database host and port of the form and always went
  to `127.0.0.1` on the SSH server. If an old SSH connection shows another address,
  edit it and type the one the SSH server sees.
- Local AI models (Ollama and compatible servers on your network) now have 10 minutes
  to answer instead of 45 seconds, enough for computers without a graphics card.
- SSH tunnels: the first connection to an unknown server shows its key
  fingerprint, and **Trust and connect** saves it in `known_hosts`. There is no
  need to run `ssh` in a terminal first. A key that changed is still rejected.
- SSH tunnels reopen by themselves when the connection drops (network cut, suspended
  computer, SSH server restarted). The status bar shows it, and new statements wait
  for it. PyroStudio never repeats a statement on its own: a write that was running
  is reported as "may or may not have been applied", and if a manual transaction was
  open, a notice says which tab lost it and how many statements were not saved.
- Read-only connections through the HTTP tunnel are now also enforced by the
  MySQL and SQLite scripts. Upload the new `pyro_tunnel.php` and
  `pyro_tunnel_sqlite.php` to your server to get it.
- Fixed: exporting a table without a primary key to Excel or CSV failed on PostgreSQL, SQL
  Server, Oracle, Firebird and SQLite.
- Fixed, Excel import and export: dates and empty yes/no cells could arrive wrong or be rejected.
- Fixed: a cast such as `price::INTEGER` was taken for a variable and the editor asked for its value.
- Fixed: the schema designer left no room for the column names, and the lists of the transfer
  wizard covered the table names.
- The six tunnel scripts are identical in `cgarciagl/Tunel-For-Python`.

## Oracle

- Connect to Oracle 12.2 or newer (tested on 21c XE and 23ai Free), directly,
  through SSH (without Oracle Instant Client), or via the `pyro_tunnel_oci.php`
  HTTP tunnel (`oci8`).
- Explorer, SQL and PL/SQL editor (`/` separators, `DBMS_OUTPUT`), grid
  editing (`ROWID` for tables without a key), schema designer, indexes,
  hierarchical `EXPLAIN PLAN` + `/*+ GATHER_PLAN_STATISTICS */` (rolled back),
  schema diff, index advisor, test data generation, ER diagram, AI assistant
  and Ragnos datasets.
- Privilege-aware server tools: dashboard and health monitor (`V$SYSSTAT`,
  `V$SGA`, `DBA_TABLESPACE_USAGE_METRICS`), process list (`V$SESSION` +
  `ALTER SYSTEM`), slow queries (`V$SQL`), lock inspector (`V$LOCK` +
  `V$TRANSACTION`), routines and packages, native sequences, table maintenance
  (`DBMS_STATS`, `REBUILD`, `SHRINK SPACE`), native partitions, and users/roles.
- `.sql` dump and restore of a schema (or some tables) without the schema
  name, readable by SQL*Plus and SQLcl too; transfers and data comparison with
  the other engines (UPPERCASE Oracle names arrive in
  lowercase, and lowercase names arrive in Oracle in UPPERCASE); Excel/CSV
  import into new Oracle tables.
- Docker demo in `docs/demo/oracle/`.

## SQL Server

- Connect to SQL Server 2017 to 2025 (tested on 2022), directly with TLS,
  through SSH, or via the `pyro_tunnel_mssql.php` HTTP tunnel (`pdo_sqlsrv` with
  Microsoft ODBC Driver 18). Direct and SSH connections need no ODBC driver.
- Explorer with a database selector, T-SQL editor (`GO` batches, `PRINT`
  messages, cancel), grid editing (one row at a time in tables without a key),
  schema designer with `IDENTITY` columns and comments, indexes, estimated plan
  and "Run with ANALYZE" (rolled back), schema diff, index advisor and Ragnos
  datasets.
- `.sql` dump and restore, transfers with the other engines, and Excel/CSV
  import and export.
- Server tools, according to the permissions of the login: dashboard, health
  monitor, process list, lock inspector, slow queries, routines, sequences,
  table maintenance, and users and roles.
- Docker demo in `docs/demo/sqlserver/`.

## Firebird

- Connect to Firebird 4.0 and 5.0 (SQL dialect 3), directly with WireCrypt,
  through SSH, or via the `pyro_tunnel_fb.php` HTTP tunnel (`pdo_firebird`).
  Direct and SSH connections need no `fbclient`.
- Explorer, SQL and PSQL editor, grid editing, schema designer, indexes,
  comments, and the native execution plan, which never runs the statement.
- Backup and restore with `gbak`, transfers with the other engines, and
  Excel/CSV import and export.
- Routines, triggers, generators, dashboard, health monitor, process list, lock
  inspector and slow queries (`MON$` tables), table maintenance, and users and
  roles.
- Docker demo in `docs/demo/firebird/`.

## DuckDB

- Open or create `.duckdb` files as a connection, with nothing to install (DuckDB 2.0.1 comes
  inside the app). Unlike [Local analysis](#local-analysis-sql-over-your-files-and-your-tables),
  which is a place to explore, this works on the file itself, with all the tools below.
- Explorer with schemas, tables, views, sequences and triggers; SQL editor with DuckDB syntax,
  grid editing, and errors explained in plain words.
- Lists, structs and maps are shown and edited as text, and kept as such in backups.
- Create and change tables, indexes and relations. DuckDB cannot alter a table that others
  reference: PyroStudio rebuilds them in one transaction and shows the SQL first.
- Back up to a `.sql` file that restores into any schema, or copy the whole file. Transfers
  with the other engines, Excel/CSV import and export, data compare, ER diagram, test data,
  anonymized export and the visual plan.
- DuckDB lets a single program write to a file. When another one has it open, such as a Python
  notebook, PyroStudio says so and offers what to do.
- Limits set by DuckDB: relations have no cascade actions, and in a row that other tables
  reference, lists and unique columns cannot be changed. There are no users, routines or
  scheduled backups, and files are opened from your computer, not through a tunnel.

## Planned after 2.0

- PostgreSQL partitions.
- Direct TLS (TCPS) connections for Oracle.
- Directory and binlog backups for PostgreSQL.
- `.sql` dumps and schema diff for Firebird.
