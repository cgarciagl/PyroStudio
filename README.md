<p align="center">
  <img src="public/logo.png" alt="PyroStudio logo" width="128" />
</p>

```
██████╗ ██╗   ██╗██████╗  ██████╗     ███████╗████████╗██╗   ██╗██████╗ ██╗ ██████╗ 
██╔══██╗╚██╗ ██╔╝██╔══██╗██╔═══██╗    ██╔════╝╚══██╔══╝██║   ██║██╔══██╗██║██╔═══██╗
██████╔╝ ╚████╔╝ ██████╔╝██║   ██║    ███████╗   ██║   ██║   ██║██║  ██║██║██║   ██║
██╔═══╝   ╚██╔╝  ██╔══██╗██║   ██║    ╚════██║   ██║   ██║   ██║██║  ██║██║██║   ██║
██║        ██║   ██║  ██║╚██████╔╝    ███████║   ██║   ╚██████╔╝██████╔╝██║╚██████╔╝
╚═╝        ╚═╝   ╚═╝  ╚═╝ ╚═════╝     ╚══════╝   ╚═╝    ╚═════╝ ╚═════╝ ╚═╝ ╚═════╝ 
```

<p align="center">
  <strong>🔥 Native, High-Performance Client for MariaDB, MySQL, PostgreSQL, SQL Server, Oracle, Firebird, SQLite & DuckDB</strong>
  <br />
  <em>Built with Tauri v2 (Rust) + React 19 (TypeScript & Tailwind CSS)</em>
  <br />
  <a href="README.es.md">Español</a> · <strong>English</strong>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/Tauri_v2-24C8D5?style=for-the-badge&logo=tauri&logoColor=white" alt="Tauri v2" />
  <img src="https://img.shields.io/badge/Rust-000000?style=for-the-badge&logo=rust&logoColor=white" alt="Rust" />
  <img src="https://img.shields.io/badge/React_19-20232A?style=for-the-badge&logo=react&logoColor=61DAFB" alt="React 19" />
  <img src="https://img.shields.io/badge/TypeScript-007ACC?style=for-the-badge&logo=typescript&logoColor=white" alt="TypeScript" />
  <img src="https://img.shields.io/badge/MariaDB-003545?style=for-the-badge&logo=mariadb&logoColor=white" alt="MariaDB" />
  <img src="https://img.shields.io/badge/MySQL-4479A1?style=for-the-badge&logo=mysql&logoColor=white" alt="MySQL" />
  <img src="https://img.shields.io/badge/PostgreSQL-4169E1?style=for-the-badge&logo=postgresql&logoColor=white" alt="PostgreSQL" />
  <img src="https://img.shields.io/badge/SQL_Server-CC2927?style=for-the-badge&logo=microsoftsqlserver&logoColor=white" alt="SQL Server" />
  <img src="https://img.shields.io/badge/Oracle-F80000?style=for-the-badge&logo=data:image/svg%2Bxml;base64,PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHdpZHRoPSIyNCIgaGVpZ2h0PSIyNCIgdmlld0JveD0iMCAwIDI0IDI0IiBmaWxsPSJub25lIiBzdHJva2U9IndoaXRlIiBzdHJva2Utd2lkdGg9IjIuMiIgc3Ryb2tlLWxpbmVjYXA9InJvdW5kIiBzdHJva2UtbGluZWpvaW49InJvdW5kIj48ZWxsaXBzZSBjeD0iMTIiIGN5PSI1IiByeD0iOSIgcnk9IjMiLz48cGF0aCBkPSJNMyA1djE0YTkgMyAwIDAgMCAxOCAwVjUiLz48cGF0aCBkPSJNMyAxMmE5IDMgMCAwIDAgMTggMCIvPjwvc3ZnPg==" alt="Oracle" />
  <img src="https://img.shields.io/badge/SQLite-003B57?style=for-the-badge&logo=sqlite&logoColor=white" alt="SQLite" />
  <img src="https://img.shields.io/badge/DuckDB-FFF000?style=for-the-badge&logo=duckdb&logoColor=black" alt="DuckDB" />
  <a href="https://github.com/cgarciagl/PyroStudio/releases/latest"><img src="https://img.shields.io/github/v/release/cgarciagl/PyroStudio?style=for-the-badge&color=E85D04&label=Release" alt="Latest Release" /></a>
  <img src="https://img.shields.io/badge/License-MIT-green?style=for-the-badge" alt="MIT License" />
</p>

<p align="center">
  <img src="docs/screenshots/en/editor-sql.png" alt="PyroStudio SQL Editor with query results" width="900" />
</p>

---

## 📌 What is PyroStudio?

**PyroStudio** is a native desktop GUI client purpose-built for database administrators (DBAs) and software developers who demand instant speed, strict credential security, and advanced diagnostics for **MariaDB, MySQL, PostgreSQL, SQL Server, Oracle and Firebird**, as well as **SQLite and DuckDB** files—without the sluggishness of traditional Electron- or Java-based tools.

Unlike generic database clients, PyroStudio natively integrates:
- **Hardened binary HTTP tunnel (PHP)** for servers behind strict firewalls or WAFs.
- **True out-of-band query cancellation** (`KILL QUERY`, `pg_cancel_backend`, `ALTER SYSTEM CANCEL SQL`) over direct connections and HTTP tunnels.
- **Defense-in-depth Safe Mode** with syntactic analysis of potentially destructive statements.
- **Hardware-accelerated Canvas Data Grid (60 FPS)** for browsing millions of cells with inline editing.
- **Streaming Excel (`.xlsx`) & CSV import/export** directly to disk without interactive row limits, plus **schema diff, data compare, and cross-engine transfers**.
- **Data exploration:** a profile of every column (distribution, nulls, outliers), one-click histogram, scatter, violin, over-time and correlation charts on tables and query results (copy or save them as images), a **pivot table** built by dragging columns, an AI reading of the profile that never sends rows, and **Open in Python** (a Jupyter notebook with the data ready in pandas). Big tables are read by sampling; pivot tables add up every row.
- **Local analysis:** SQL over CSV, Parquet and JSON files, joined with tables from any of your connections and saved as a local copy that works offline. Powered by DuckDB, built into the app.
- **Queries from the browser:** the [PyroStudio Bridge](https://github.com/cgarciagl/pyrostudio-bridge) extension for Chrome and Edge sends the SQL you select on a page to a new tab, without running it.
- **Backup and restore:** `.sql` files or compressed folders that can be verified, with differential and incremental copies (MariaDB/MySQL), and scheduled backups with retention (MariaDB/MySQL and PostgreSQL). SQLite and Firebird use their native formats, and DuckDB a `.sql` file or a copy of the database.
- **Performance diagnostics suite:** visual EXPLAIN, heuristic Index Advisor, `slow_log` / `pg_stat_statements` viewer, and interactive session termination.
- **Project Workspaces:** share connections and SQL favorites per folder/team without ever exposing secrets (see [docs/WORKSPACES.md](docs/WORKSPACES.md)).
- **Ragnos dataset generator:** right-click a table to produce a [Ragnos](https://github.com/cgarciagl/Ragnos) dataset spec (see [With Ragnos](#-with-ragnos)).
- **Full UI & AI responses in three languages (English / Español / Português):** switch languages anytime from the initial tour or Settings → Appearance and language.

---

## 📸 Screenshots

> Screenshots come from the real application with sample data. To explore it without setting up any server, open the built-in **SQLite demo database** (*Try demo* button on the connections screen).

<p align="center">
  <img src="docs/screenshots/en/conexiones.png" alt="Saved connections as cards" width="900" /><br />
  <b>Connections</b> — engine, address, environment, and last use on every card; the most recent ones come first.
</p>

<table>
  <tr>
    <td width="50%"><img src="docs/screenshots/en/cuadricula-datos.png" alt="Data grid" /></td>
    <td width="50%"><img src="docs/screenshots/en/grafica-resultados.png" alt="Result chart" /></td>
  </tr>
  <tr>
    <td><b>Canvas Data Grid</b> — smooth navigation across thousands of rows, inline editing, and visual filters.</td>
    <td><b>Instant Charts</b> — turn any table or query result into histograms, scatter, violin, bar, line, or pie charts in one click.</td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/en/diagrama-er.png" alt="Entity-relationship diagram" /></td>
    <td><img src="docs/screenshots/en/plan-explain-tema-claro.png" alt="EXPLAIN plan in light theme" /></td>
  </tr>
  <tr>
    <td><b>ER Diagram</b> — automatically generated tables, views, and relationships; exportable.</td>
    <td><b>EXPLAIN Plan</b> — spots <i>full table scans</i> and index usage (shown here in light theme).</td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/en/estructura-tabla.png" alt="Table structure" /></td>
    <td><img src="docs/screenshots/en/paleta-comandos.png" alt="Command palette" /></td>
  </tr>
  <tr>
    <td><b>Schema Designer</b> — editable columns, keys, and default values with live DDL preview.</td>
    <td><b>Command Palette</b> (<code>Ctrl+P</code>) — any action, table, or query a keystroke away.</td>
  </tr>
</table>

### 🔎 Data Exploration

<table>
  <tr>
    <td width="50%"><img src="docs/screenshots/en/perfil-datos.png" alt="Profile of every column of a table" /></td>
    <td width="50%"><img src="docs/screenshots/en/grafica-violin.png" alt="Violin chart of order totals by status" /></td>
  </tr>
  <tr>
    <td><b>Column Profile</b> — distribution, nulls, distinct values, range, and outliers of every column; click a bar to see its rows.</td>
    <td><b>Charts From Any Table</b> — histogram, scatter, violin, and correlations, ready without configuring anything; copy or save them as PNG.</td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/en/grafica-tiempo.png" alt="Order totals over time" /></td>
    <td><img src="docs/screenshots/en/abrir-en-python.png" alt="Open in Python dialog with the notebook preview" /></td>
  </tr>
  <tr>
    <td><b>Over Time</b> — totals per day, week, month, quarter, or year, added up by the server from every row.</td>
    <td><b>Open in Python</b> — a Jupyter notebook with the data ready in pandas; personal data can be masked first.</td>
  </tr>
  <tr>
    <td colspan="2"><img src="docs/screenshots/en/tabla-dinamica.png" alt="Pivot table of sales by category, city and year" /></td>
  </tr>
  <tr>
    <td colspan="2"><b>Pivot Table</b> — drag columns to rows, columns, and values, as in Excel, without writing SQL; the server adds up every row, and a click on a figure shows the rows behind it.</td>
  </tr>
  <tr>
    <td colspan="2"><img src="docs/screenshots/en/analisis-local.png" alt="SQL joining a CSV file with a MariaDB table" /></td>
  </tr>
  <tr>
    <td colspan="2"><b>Local Analysis</b> — join CSV, Parquet, and JSON files with tables from any connection, using SQL on your own computer; save it all as a copy that works offline.</td>
  </tr>
</table>

### 🤖 AI Assistants

<table>
  <tr>
    <td width="50%"><img src="docs/screenshots/en/ia-generar-sql.png" alt="AI Assistant generating SQL from natural language" /></td>
    <td width="50%"><img src="docs/screenshots/en/ia-agente-bd.png" alt="Database Agent auditing a schema" /></td>
  </tr>
  <tr>
    <td><b>Natural Language → SQL</b> — describe the data you need and the assistant writes the query using your real schema; insert or run it in one click.</td>
    <td><b>Database Agent</b> — inspects tables, indexes, server health, and <code>EXPLAIN</code> plans with read-only tools and delivers a diagnostic report with reviewable scripts (MariaDB/MySQL, PostgreSQL).</td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/en/ia-optimizar.png" alt="AI Assistant optimizing a query" /></td>
    <td><img src="docs/screenshots/en/ia-ajustes.png" alt="AI settings with providers and privacy mode" /></td>
  </tr>
  <tr>
    <td><b>Explain, Optimize, Fix & Document</b> — one-click actions on your editor query: rewrites, index suggestions, edge-case tests, and technical docs.</td>
    <td><b>Bring Your Own Model</b> — Gemini, OpenAI, Anthropic, OpenRouter, Ollama, or any OpenAI-compatible endpoint. <b>Privacy Mode</b> restricts AI strictly to local models.</td>
  </tr>
</table>

> The AI answers in these screenshots are real output from small local models (Qwen 2.5 7B on Ollama, CPU only).

### 🩺 Diagnostics & Safety

<table>
  <tr>
    <td width="50%"><img src="docs/screenshots/en/panel-control.png" alt="Dashboard with live engine metrics" /></td>
    <td width="50%"><img src="docs/screenshots/en/asesor-indices.png" alt="Index Advisor detecting redundant indexes" /></td>
  </tr>
  <tr>
    <td><b>Dashboard</b> — live QPS, buffer pool hit rate, connections, and lock waits, plus storage breakdown per table.</td>
    <td><b>Index Advisor</b> — detects redundant indexes and unindexed foreign keys with proposed <code>ALTER TABLE</code> scripts (never executed automatically).</td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/en/inspector-bloqueos.png" alt="Locks inspector with contention tree" /></td>
    <td><img src="docs/screenshots/en/modo-seguro.png" alt="Safe Mode intercepting a DELETE without WHERE" /></td>
  </tr>
  <tr>
    <td><b>Locks Inspector</b> — contention tree showing who blocks whom, with one-click <code>KILL QUERY</code> / <code>KILL CONNECTION</code>.</td>
    <td><b>Safe Mode</b> — intercepts destructive statements, estimates impact via <i>dry run</i>, and requires explicit confirmation.</td>
  </tr>
</table>

### 🔄 Cross-Connection Migration & Data Transfer

<p align="center">
  <img src="docs/screenshots/en/migracion-transferencia.png" alt="Cross-connection and cross-engine data transfer wizard" width="900" />
</p>

> **4-Step Migration Wizard** — transfers tables (structure, data, or both), views, routines, triggers, and events across databases and saved connections, with automatic type and DDL translation between **MariaDB/MySQL, PostgreSQL, SQL Server, Oracle, Firebird, SQLite and DuckDB**, SQL preview, and real-time progress.

---

## 🧩 With Ragnos

[Ragnos](https://github.com/cgarciagl/Ragnos) is a declarative CRUD framework on CodeIgniter 4, by the same author, and PyroStudio is its database tool. Right-click any table → **Generate Ragnos dataset...**: PyroStudio reads the table (MariaDB/MySQL, PostgreSQL, SQL Server, Oracle, Firebird or SQLite) and writes a **dataset spec** (JSON, validated against Ragnos' schema). Ragnos turns it into the controller:

```bash
php spark ragnos:make --from-spec=productos.json             # creates the controller
php spark ragnos:make --from-spec=productos.json --dry-run   # shows the PHP without writing
```

PyroStudio never writes PHP, so the generated code always follows your Ragnos version. Types, rules, enums, booleans, foreign keys (as `search`) and the auto-increment key come from the schema; you edit labels, grid, sorting, permissions and the menu entry before saving. With your project folder chosen, **Preview** and **Create** run the command from the dialog. No connection data is ever written to the spec.

<table>
  <tr>
    <td width="50%"><img src="docs/screenshots/en/ragnos-dataset.png" alt="Generate Ragnos dataset dialog" /></td>
    <td width="50%"><img src="docs/screenshots/ragnos-resultado.png" alt="The generated dataset running in Ragnos" /></td>
  </tr>
  <tr>
    <td align="center"><sub>Spec drafted from the table, validated as you edit</sub></td>
    <td align="center"><sub>The generated dataset in the Ragnos demo</sub></td>
  </tr>
  <tr>
    <td width="50%"><img src="docs/screenshots/en/ragnos-menu.png" alt="Generate Ragnos dataset in the table context menu" /></td>
    <td width="50%"><img src="docs/screenshots/en/ragnos-validacion.png" alt="Validation errors with their JSON path" /></td>
  </tr>
  <tr>
    <td align="center"><sub>Right-click any table</sub></td>
    <td align="center"><sub>Every error with its path; an invalid spec is never saved</sub></td>
  </tr>
  <tr>
    <td colspan="2"><img src="docs/screenshots/ragnos-resultado-formulario.png" alt="Form of the generated dataset in Ragnos" /></td>
  </tr>
  <tr>
    <td colspan="2" align="center"><sub>The generated form in Ragnos: labels, search on the foreign key and money fields</sub></td>
  </tr>
</table>

Full guide: [docs/RAGNOS.md](docs/RAGNOS.md). Requires Ragnos 2.0 or later.

---

## 💻 System Requirements & Compatibility

### Supported Operating Systems
- **Windows:** Windows 10 (1809+) and Windows 11 (x64 / ARM64). Requires *Microsoft Edge WebView2* (preinstalled on Windows 11 and up-to-date Windows 10).
- **macOS:** macOS 11 Big Sur, macOS 12 Monterey, macOS 13 Ventura, macOS 14 Sonoma or newer (Apple Silicon M1/M2/M3/M4 and Intel x64).
- **Linux:** Ubuntu 22.04+, Debian 11+, Fedora 38+, Arch Linux. Requires WebKitGTK 4.1 (`libwebkit2gtk-4.1-0`).

### Supported Database Engines
- **MariaDB:** 10.3, 10.4, 10.5, 10.6, 10.11 LTS, 11.0, 11.4 LTS or newer.
- **MySQL:** 5.7, 8.0, 8.4 LTS, 9.0 or newer.
- **Percona Server / AWS Aurora MySQL:** Fully compatible over the standard MySQL protocol.
- **SQLite:** `.db`, `.sqlite`, `.sqlite3`, and `.db3` files (bundled SQLite 3, zero system dependencies), local or via the `tunnel/pyro_tunnel_sqlite.php` HTTP tunnel.
- **DuckDB:** `.duckdb`, `.ddb` and `.db` files (bundled DuckDB 2.0.1, nothing to install), on your computer.
- **PostgreSQL:** 13 or newer (tested on 16 and 17), directly, through SSH or via the `tunnel/pyro_tunnel_pgsql.php` HTTP tunnel.
- **Oracle:** 12.2 or newer (tested on 21c XE and 23ai Free), directly, through SSH or via the `tunnel/pyro_tunnel_oci.php` HTTP tunnel. No Oracle Instant Client needed for direct/SSH connections.
- **SQL Server:** 2017 to 2025 (tested on 2022), directly, through SSH or via the `tunnel/pyro_tunnel_mssql.php` HTTP tunnel (`pdo_sqlsrv`). No ODBC driver needed for direct/SSH connections.
- **Firebird:** 4.0 and 5.0, SQL dialect 3, directly, through SSH or via the `tunnel/pyro_tunnel_fb.php` HTTP tunnel (`pdo_firebird`). Pure-Rust wire protocol for direct/SSH connections (no `fbclient` required).

#### Engine Feature Matrix

| Feature | MariaDB / MySQL | PostgreSQL | SQL Server | Oracle | SQLite | Firebird | DuckDB |
| :--- | :---: | :---: | :---: | :---: | :---: | :---: | :---: |
| Direct TCP / local file | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| SSH tunnel | ✅ | ✅ | ✅ | ✅ | — | ✅ | — |
| HTTP tunnel (PHP) | ✅ | ✅ | ✅ *(`pdo_sqlsrv`)* | ✅ *(`oci8`)* | ✅ | ✅ *(`pdo_firebird`)* | — |
| TLS / SSL | ✅ | ✅ | ✅ | — *(SSH / TCPS via tunnel)* | — | ✅ *(WireCrypt)* | — |
| Data grid & inline editing | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Schema designer & indexes | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| EXPLAIN plan | ✅ | ✅ *(+ ANALYZE)* | ✅ *(+ ANALYZE)* | ✅ *(+ ANALYZE)* | ✅ | ✅ *(native, non-executing)* | ✅ |
| Backup & restore | ✅ | ✅ | ✅ | ✅ | ✅ *(`VACUUM INTO`)* | ✅ *(`gbak`)* | ✅ *(`.sql` or file copy)* |
| Cross-engine transfer & data compare | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Schema diff | ✅ | ✅ | ✅ | ✅ | — | — | — |
| Excel (`.xlsx`) / CSV import & export | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Data profile, charts, pivot table & Open in Python | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Local analysis & export to Parquet | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Server tools *(dashboard, locks, processes, slow queries)* | ✅ | ✅ | ✅ *(by permission)* | ✅ *(V$ privileges)* | — | ✅ *(MON$)* | — |
| ER diagram, AI assistant & Ragnos datasets | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ *(no Ragnos)* |

### PostgreSQL Support & Features
- **Schemas as databases:** the connection profile picks the PostgreSQL database and the explorer lists its schemas; `search_path` follows the selected schema. Schemas are created and dropped from the explorer.
- **Editing and design:** grid edits (tables without a primary key are narrowed to one row with `ctid`; enum columns are edited from a list of their values), schema designer with transactional migrations (`ALTER COLUMN ... TYPE ... USING`, identity columns, `COMMENT ON`).
- **Dump, restore and transfer:** schema-independent `.sql` dumps that restore without superuser rights, also as scheduled profiles with retention (while the app is open and connected), plus transfers with the other engines.
- **Server tools:** dashboard and health monitor (`pg_stat_database`), process list with cancel/terminate, slow queries (`pg_stat_statements`), visual EXPLAIN and `EXPLAIN ANALYZE` (always rolled back, so it never leaves changes), lock inspector (`pg_blocking_pids`), VACUUM/ANALYZE/REINDEX, functions, procedures, triggers, sequences, roles and privileges.
- **Index advisor, schema diff, test data and ER diagram:** with PostgreSQL syntax; foreign keys that point into another schema are drawn too.
- **AI assistant:** prompts and safety rules for the PostgreSQL dialect, including EXPLAIN plans in the context.
- **HTTP tunnel:** `pyro_tunnel_pgsql.php` needs PHP's `pgsql` extension and has the same security as the MySQL tunnel.

<table>
  <tr>
    <td width="33%"><img src="docs/screenshots/en/postgres-rejilla-enum.png" alt="PostgreSQL grid editing an enum column from a list" /></td>
    <td width="33%"><img src="docs/screenshots/en/postgres-diagrama-er.png" alt="ER diagram with a foreign key into another schema" /></td>
    <td width="33%"><img src="docs/screenshots/en/postgres-explain-analyze.png" alt="EXPLAIN ANALYZE with estimated and actual rows per node" /></td>
  </tr>
  <tr>
    <td align="center"><sub>Enum columns edited from a list</sub></td>
    <td align="center"><sub>ER diagram across schemas</sub></td>
    <td align="center"><sub>EXPLAIN ANALYZE, rolled back</sub></td>
  </tr>
</table>

#### Try it with Docker
`docs/demo/postgres/` has a `docker-compose.yml` that starts PostgreSQL 17 with a small store spread over two schemas (`shop` and `geo`), with enums, a trigger, a view and a few thousand rows:

```bash
cd docs/demo/postgres
docker compose up -d   # or PYRO_DEMO_PORT=55432 docker compose up -d if 5432 is taken
```

Then connect with host `localhost`, port `5432`, user `pyro`, password `pyro` and database `pyrodemo`, and open the `shop` schema.

### PostgreSQL Limitations
- Not yet available: partitions, events (pg_cron), directory/binlog backups.
- Over the HTTP tunnel each request opens its own connection, so session state (temporary tables, `SET`) does not persist between requests.

### Oracle Support & Features
- **Schemas as databases:** the connection profile picks the service name (or holds a full connect descriptor) and the explorer lists the schemas; synonyms are included in autocompletion.
- **Editor & EXPLAIN:** SQL and PL/SQL with SQL*Plus-style `/` separators, `DBMS_OUTPUT`, compile errors of procedures, cancel (needs `ALTER SYSTEM`), hierarchical visual `EXPLAIN PLAN` from `PLAN_TABLE` + `DBMS_XPLAN`, and live `/*+ GATHER_PLAN_STATISTICS */` execution telemetry (`DBMS_XPLAN.DISPLAY_CURSOR`) always rolled back.
- **Grid:** exact `NUMBER`s, `DATE` with time, `TIMESTAMP WITH TIME ZONE` with its offset, `RAW` as hex, `CLOB` editing; `XMLType`, `LONG` and `SDO_GEOMETRY` are read-only. Tables without a primary key are narrowed to one row with `ROWID`. Oracle stores an empty string as NULL, and the editors say so.
- **Schema designer, diff & index advisor:** `MODIFY (...)`, identity columns, `COMMENT ON`, foreign keys with `ON DELETE CASCADE`/`SET NULL`, `BITMAP` and function-based indexes, schema diff with Oracle DDL, index advisor, and test data generation. Oracle DDL is not transactional: if a step fails, PyroStudio says how many statements were already applied.
- **Server tools (privilege-aware):** privileges on `V$` views and `SESSION_PRIVS` are probed on connect to show only the tools the user can access — dashboard and health monitor (`V$SYSSTAT`, `V$SGA`, `DBA_TABLESPACE_USAGE_METRICS`), process list (`V$SESSION` + `ALTER SYSTEM`), slow queries (`V$SQL`), lock inspector (`V$LOCK` + `V$TRANSACTION`), routines including **packages**, native sequences (excluding identity sequences), table maintenance (`DBMS_STATS`, `ALTER INDEX REBUILD`, `SHRINK SPACE`, `VALIDATE STRUCTURE`), native partitions, and users/roles/grants.
- **Ragnos datasets, ER diagram and AI assistant** with Oracle's types, names and dialect.
- **Backup, restore & transfers:** `.sql` dump read in one `READ ONLY` transaction (sequences, `DBMS_METADATA` tables, `INSERT ALL` / PL/SQL `BLOB` data, routines, packages, indexes, FKs, comments, views, materialized views, triggers), cross-engine transfers with target case adaptation, data comparison, and Excel/CSV import.
- **HTTP tunnel:** `pyro_tunnel_oci.php` uses PHP's `oci8` extension (requires Oracle Instant Client on the web server) with the same security model as `pyro_tunnel.php` and default port `1521`.

<table>
  <tr>
    <td width="33%"><img src="docs/screenshots/en/oracle-paquete.png" alt="Oracle package specification and body in the routine editor" /></td>
    <td width="33%"><img src="docs/screenshots/en/oracle-panel-control.png" alt="Oracle dashboard with V$SYSSTAT metrics" /></td>
    <td width="33%"><img src="docs/screenshots/en/oracle-diagrama-er.png" alt="ER diagram of the Oracle demo schema" /></td>
  </tr>
  <tr>
    <td align="center"><sub>Packages, spec and body</sub></td>
    <td align="center"><sub>Dashboard from V$ views</sub></td>
    <td align="center"><sub>ER diagram of the demo store</sub></td>
  </tr>
</table>

#### Try Oracle with Docker
`docs/demo/oracle/` includes a `docker-compose.yml` using `gvenzl/oracle-free:23-slim-faststart` with a sample store schema (tables, identity PKs, partitions, sequence, view, function, package and trigger):

```bash
cd docs/demo/oracle
docker compose up -d   # or PYRO_DEMO_PORT=1522 docker compose up -d if 1521 is taken
```

Connect with host `localhost`, port `1521`, user `pyro`, password `pyro` and service `FREEPDB1` (or user `system`, password `pyroadmin` to try DBA/`V$` server tools).

### Oracle Limitations
- Direct TLS (TCPS) connections are not yet available (use SSH tunnel or TCPS via `pyro_tunnel_oci.php`).
- Dumps leave out `LONG`, `BFILE` and object-type columns (with a warning), and restoring never creates the schema: Oracle schemas are users.
- An existing column cannot be turned into an identity column (Oracle does not allow it): add a new one.

### SQL Server Support & Features
- **Schemas as databases:** the connection profile picks the database and the explorer lists its schemas; the selector above the tree switches to another database on the server.
- **Editor and plans:** T-SQL with `GO` batches and `PRINT` messages, cancel, estimated plan, and "Run with ANALYZE" (rolled back).
- **Editing and design:** grid edits (one row at a time in tables without a key), schema designer with `IDENTITY` columns and comments, indexes, schema diff and index advisor.
- **Ragnos datasets:** `bit`, `nvarchar(max)`, `datetime2`, `money` and tables outside `dbo` are read as Ragnos reads them.
- **Dump, restore and transfer:** `.sql` dump and restore, transfers with the other engines, and Excel/CSV import and export.
- **Server tools (by permission):** dashboard, health monitor, processes, lock inspector, slow queries, routines, sequences, maintenance, and users and roles.

<table>
  <tr>
    <td width="33%"><img src="docs/screenshots/en/sqlserver-rejilla.png" alt="SQL Server grid with the database selector above the explorer" /></td>
    <td width="33%"><img src="docs/screenshots/en/sqlserver-panel-control.png" alt="SQL Server dashboard with storage by table" /></td>
    <td width="33%"><img src="docs/screenshots/en/sqlserver-ragnos.png" alt="Ragnos dataset generated from a SQL Server table" /></td>
  </tr>
  <tr>
    <td align="center"><sub>Explorer with database selector</sub></td>
    <td align="center"><sub>Dashboard with storage by table</sub></td>
    <td align="center"><sub>Ragnos dataset from a table</sub></td>
  </tr>
</table>

#### Try SQL Server with Docker
`docs/demo/sqlserver/` starts SQL Server 2022 (Developer Edition, without sample tables): run `docker compose up -d` there and connect with host `localhost`, port `1433`, user `sa` and password `PyroPass1!`.

### Firebird Support & Features
- **One database per connection:** the profile takes the path or alias of the database on the server (Firebird 4.0 and 5.0, dialect 3).
- **Editing and design:** SQL and PSQL editor, grid edits, schema designer, indexes and comments. Keys filled by a generator and a trigger are recognized as auto-increment.
- **Ragnos datasets:** uppercase names, generator + trigger keys and `SMALLINT CHECK (x IN (0, 1))` switches are read as Ragnos reads them.
- **Execution plan:** the native plan, which never runs the statement.
- **Backup, restore and transfer:** `gbak` backup and restore, transfers with the other engines, and Excel/CSV import and export.
- **Server tools:** dashboard, health monitor, processes, lock inspector and slow queries (`MON$` tables), routines, triggers, generators, maintenance, and users and roles.

<table>
  <tr>
    <td width="33%"><img src="docs/screenshots/en/firebird-rejilla.png" alt="Firebird grid with a BOOLEAN column" /></td>
    <td width="33%"><img src="docs/screenshots/en/firebird-panel-control.png" alt="Firebird dashboard from the MON$ tables" /></td>
    <td width="33%"><img src="docs/screenshots/en/firebird-diagrama-er.png" alt="ER diagram of the Firebird demo store" /></td>
  </tr>
  <tr>
    <td align="center"><sub>Data grid</sub></td>
    <td align="center"><sub>Dashboard from MON$ tables</sub></td>
    <td align="center"><sub>ER diagram of the demo store</sub></td>
  </tr>
</table>

#### Try Firebird with Docker
`docs/demo/firebird/` starts Firebird 5 with a small store (identity and generator keys, triggers, a view, a procedure and 240 orders): run `docker compose up -d` there and connect with host `localhost`, port `3050`, user `pyro`, password `pyro` and database `/var/lib/firebird/data/pyro.fdb`.

### SQLite Support & Features
- **Engine support:** Local or remote SQLite 3 files via `tunnel/pyro_tunnel_sqlite.php`.
- **Inspection & browsing:** Explorer for tables, columns, indexes, foreign keys, triggers, and views.
- **Safe editing via `rowid`:** Tables without an explicit primary key can be safely edited via `rowid` (shown as the leading identifier column).
- **Schema modifications (DDL):** Transparent table rebuilds following the [official 12-step procedure](https://www.sqlite.org/lang_altertable.html#otheralter) with full SQL script preview before applying.
- **EXPLAIN QUERY PLAN:** Built-in hierarchical parser with tree and table visualizations.
- **Non-blocking hot backup:** Instant backup via `VACUUM INTO` without blocking concurrent readers.
- **Excel import & export:** SQLite dialect support (`INSERT OR IGNORE`, `ON CONFLICT DO UPDATE`, native SQLite types).
- **SQLite-aware AI assistant:** Direct schema introspection without relying on `information_schema`.
- **Adapted Safe Mode:** Classifies `PRAGMA` statements distinguishing read-only inspections from configuration changes.

### SQLite Limitations
- No users/privileges, routines, events, sequences, partitions, system-versioned tables, health monitor, process list, or schema diff: the UI automatically hides unsupported features via `ServerCapabilities`.
- A single database connection is used per open file (to keep `ATTACH`, `TEMP` tables, and `PRAGMA` state consistent), so very long-running queries hold the connection until completed or cancelled.
- Over the HTTP tunnel, each request opens the file independently (`ATTACH` does not persist across requests) and out-of-band cancellation is not supported.

### DuckDB Support & Features
- **Files as connections:** open or create `.duckdb` files; the explorer shows their schemas, tables, views, sequences and triggers.
- **Editing and design:** grid edits (`rowid` for tables without a key), lists, structs and maps as text, and a schema designer that rebuilds the tables DuckDB cannot alter, in one transaction and with the SQL in view.
- **Backup, restore and transfer:** `.sql` dumps that restore into any schema, copies of the whole file, and transfers with the other engines.
- **Busy files:** DuckDB lets a single program write to a file; if a Python notebook has it open, PyroStudio says so and explains what to do.

<table>
  <tr>
    <td width="33%"><img src="docs/screenshots/en/duckdb-rejilla.png" alt="DuckDB grid with list and struct columns" /></td>
    <td width="33%"><img src="docs/screenshots/en/duckdb-plan.png" alt="DuckDB plan as a tree, with rows per step" /></td>
    <td width="33%"><img src="docs/screenshots/en/duckdb-respaldo.png" alt="DuckDB backup: SQL file or copy of the whole file" /></td>
  </tr>
  <tr>
    <td align="center"><sub>Lists and structs, shown and edited as text</sub></td>
    <td align="center"><sub>Visual plan, step by step</sub></td>
    <td align="center"><sub>Back up to <code>.sql</code> or copy the whole file</sub></td>
  </tr>
</table>

### DuckDB Limitations
- Relations have no cascade actions. In a row that other tables reference, DuckDB does not allow changing lists or unique columns.
- No users, routines, events, server tools, scheduled backups, schema diff or tunnels.

---

## 📥 Installation

### Prebuilt Binaries
Download the installer or binary for your platform from [GitHub Releases](https://github.com/cgarciagl/PyroStudio/releases):

- **Windows:**
  - `Pyro-Studio_Setup.exe` (Standard NSIS installer)
  - `Pyro-Studio.msi` (Enterprise MSI installer for Group Policy / MDM)
  - `PyroStudio_vX.Y.Z_x64_portable.exe` (Portable executable — no installation or admin rights required)
    - Requires **Microsoft Edge WebView2** (included in Windows 11 and most Windows 10 systems). If it fails to launch, install the [WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/) or use one of the installers.
    - "Portable" means no installation is required: connections, preferences, and encrypted credentials are still stored in your user profile and Windows Credential Manager, not next to the `.exe`.
- **macOS:**
  - `Pyro-Studio.dmg` (Universal binary: Apple Silicon & Intel. Drag and drop to `Applications`)
- **Linux:**
  - `pyro-studio.AppImage` (Portable executable: `chmod +x` and run)
  - `pyro-studio_amd64.deb` (Debian / Ubuntu: `sudo dpkg -i pyro-studio_amd64.deb`)

### First Launch (Unsigned Binaries)
PyroStudio is open-source software whose binaries are built automatically by GitHub Actions **without a commercial code-signing certificate** (Authenticode on Windows / Apple Developer ID on macOS). Your OS may show a one-time warning when opening a downloaded binary for the first time:

- **macOS:** Because the app is not notarized by Apple, macOS may report it as "damaged" or from an "unverified developer". After dragging it to `Applications`, run in Terminal:
  ```bash
  xattr -cr "/Applications/Pyro Studio.app"
  ```
  Alternatively, attempt to open it once and go to **System Settings → Privacy & Security → Open Anyway**.
- **Windows:** If SmartScreen appears ("Windows protected your PC"), click **More info → Run anyway**, or unblock the file beforehand via Properties → **Unblock** (or in PowerShell: `Unblock-File .\PyroStudio_*.exe`).
- **Linux (AppImage / `.deb` / `.rpm`):** No signing warnings. For AppImage, mark it executable with `chmod +x Pyro*.AppImage` (on recent Ubuntu releases, install `libfuse2` or `libfuse2t64` if needed).

---

## 🔌 First Connection Guide

When launching PyroStudio, the connection profile manager appears:

1. **Create Profile:** Click **New Connection** and assign a recognizable name (e.g., `Production Store`, `Local Dev`).
2. **Choose Environment:** Pick `Local`, `Development`, `Staging`, or `Production`.
   > [!IMPORTANT]
   > Connections marked as **Production** automatically enable reinforced visual alerts in the header and enforce Safe Mode confirmation on any potentially destructive operation.
3. **Connection Type:**
   - **Direct TCP:** Provide Host, Port (default `3306` for MariaDB/MySQL, `5432` for PostgreSQL, `1521` for Oracle, `1433` for SQL Server, `3050` for Firebird), Username, Password, and optional default Database or Service name.
   - **SSH Tunneling:** Reach databases isolated in private networks through an SSH bastion host. Host and Port are those of the database, as that server sees them.
   - **HTTP Tunnel (PHP):** For shared hosting or web-only access. Upload `tunnel/pyro_tunnel.php` to your HTTP server and enter the tunnel URL.
     The script is secure by default: it **requires an auth token** (`PYRO_TUNNEL_TOKEN`, minimum 16 characters; without it every request is rejected) and only connects to `localhost` databases.
     1. Click **"Generate token"** in the "Tunnel token" field and copy the generated snippet to your server (`PYRO_TUNNEL_TOKEN=...` or `$tunnelToken = '...';`).
     2. If the database is on another host, add it to `PYRO_TUNNEL_ALLOWED_DB_HOSTS` (comma-separated): exact host (`db.example.com`), subdomains (`*.example.com`), CIDR (`10.0.0.0/8`), or `*`. Cloud metadata ranges (`169.254.0.0/16`, Alibaba, Oracle, AWS IPv6) and other special ranges are always blocked.
     3. Only ports `3306` and `3307` are allowed by default. For others, set `PYRO_TUNNEL_ALLOWED_DB_PORTS` (e.g., `3306,3300-3310` or `*`).
     4. For remote databases, encrypt the tunnel → database hop with `PYRO_TUNNEL_DB_TLS=preferred` or `required` (default `off`).
     5. After 5 invalid tokens from an IP within 5 minutes, the tunnel temporarily rate-limits it (HTTP 429). Configure with `PYRO_TUNNEL_RATE_LIMIT=off` or `PYRO_TUNNEL_TRUSTED_PROXY=1`.

     See the full `PYRO_TUNNEL_*` reference in [SECURITY.md](SECURITY.md#variables-de-entorno).
4. **TLS / SSL Security:**
   - By default, PyroStudio validates certificates against your system CA store.
   - You can attach a custom Certificate Authority (`Custom CA Path`).
   - Disabling TLS verification requires explicit confirmation to prevent MitM attacks.
5. **SSH:** the first time you connect to a server, PyroStudio shows its key fingerprint. Compare it with the one your administrator gives you and click **Trust and connect** to save it.
6. **Test & Connect:** Click **Test Connection** to verify latency and credentials. Passwords are stored automatically in the local AES-256-GCM encrypted vault.

---

## 🛡️ Safe Mode & Technical Boundaries

PyroStudio implements a syntactic risk analyzer in `src-tauri/src/db/safe_mode.rs`:

- **Flagged Critical Operations:**
  - `DELETE` or `UPDATE` without a `WHERE` clause (or with `WHERE` only inside string literals).
  - `DROP TABLE`, `DROP DATABASE`, `DROP PROCEDURE`, `DROP TRIGGER`, `DROP INDEX`.
  - `TRUNCATE TABLE`.
  - Multi-statement batches hiding destructive commands after a semicolon.
- **Confirmation:** The confirmation modal estimates affected rows via dry run and requires typing the object name or explicitly accepting the risk before sending the statement.
- **Known Security Boundary:** *Safe Mode is a defense-in-depth safeguard against human mistakes, NOT an absolute security guarantee or a substitute for least-privilege database accounts.* Grant read-only (`SELECT`) privileges to accounts that do not need write access in production.

---

## ⚡ Out-of-Band Query Cancellation

- In the SQL editor (`QueryEditorTab`), each executed query receives a unique tracking ID (`query_id`).
- You can cancel long-running queries at any time via the **Cancel** button or by setting a configurable timeout (5s, 10s, 30s, 60s, 120s, or Unlimited).
- Cancellation propagates to the Rust backend, issuing a direct `KILL QUERY` (MariaDB/MySQL), `pg_cancel_backend` (PostgreSQL), or `ALTER SYSTEM CANCEL SQL` (Oracle), and the native cancel request of SQL Server and Firebird, over direct connections and the PHP HTTP tunnel (where supported).

---

## ⌨️ Key Keyboard Shortcuts

| Shortcut (Windows / Linux) | Shortcut (macOS) | Action | Description |
| :--- | :--- | :--- | :--- |
| `Ctrl + P` | `⌘P` | **Command Palette** | One search for tables, queries, tools, and actions |
| `Ctrl + K` | `⌘K` | **Smart Search** | Finds tables and columns by meaning, with AI |
| `Ctrl + Enter` | `⌘ + Enter` | **Run Query** | Executes the statement under the cursor or current selection |
| `Ctrl + Shift + Enter` | `⌘ + Shift + Enter` | **EXPLAIN Plan** | Analyzes the query execution plan |
| `Ctrl + B` | `⌘B` | **Toggle Sidebar** | Collapses or expands the schema explorer sidebar |
| `Ctrl + H` | `⌘H` | **SQL History** | Persistent chronological query log |
| `Ctrl + S` | `⌘S` | **Favorites / Snippets** | Categorized catalog of saved queries |
| `Ctrl + ,` | `⌘,` | **Settings** | Every setting and shortcut, with its own search |
| `F5` / `Ctrl + R` | `⌘R` | **Refresh Schema** | Reloads the list of databases and tables |

---

## 🛠️ Local Development & Testing

### 1. Clone the repository
```bash
git clone https://github.com/cgarciagl/PyroStudio.git
cd PyroStudio
```

### 2. Install frontend dependencies
```bash
pnpm install
```

### 3. Run automated tests
```bash
# Backend tests (Rust)
cargo test --manifest-path src-tauri/Cargo.toml

# Rust formatting check
cargo fmt --check --manifest-path src-tauri/Cargo.toml

# Frontend tests (Vitest)
pnpm test
```

### 4. Run in development mode
```bash
pnpm run tauri:dev
```

### 5. Local production build
- **Windows (PowerShell):**
  ```powershell
  pnpm run build
  pnpm run tauri:build --no-bundle
  Copy-Item -Path "src-tauri\target\release\pyro-studio.exe" -Destination "PyroStudio.exe" -Force
  ```
- **macOS (Terminal):**
  ```bash
  pnpm run build
  pnpm run tauri:build
  # The .app bundle will be at: src-tauri/target/release/bundle/macos/Pyro Studio.app
  ```

---

## ❓ FAQ & Troubleshooting

#### 1. Why can't I edit cells in a specific table?
If the table has **no Primary Key**, behavior depends on your preference (`Ctrl+,` → Safety):
- **Full Row Mode (default):** Uses all row columns as a composite predicate (`WHERE col1 <=> val1 AND ... LIMIT 1`), enabling safe interactive editing and deletion.
- **Strict Mode:** Blocks edits on tables without a primary key to prevent accidental updates of identical duplicate rows.

#### 2. `ERR_CONNECTION_REFUSED` when opening a locally compiled executable
If you compiled directly with `cargo build --release` inside `src-tauri`, the frontend static assets (`dist/`) were not embedded in the binary. Always build with `pnpm run build` followed by `pnpm run tauri:build`.

#### 3. `Access denied for user` when trying to kill or cancel queries
Terminating another user's queries or sessions requires `PROCESS` or `SUPER` in MariaDB/MySQL, `pg_signal_backend` (or superuser) in PostgreSQL, or `ALTER SYSTEM` in Oracle. Contact your database administrator for the required grants.

---

## 🤝 Contributing & Community

Contributions of code, documentation, and bug reports are welcome:
- Read our [Contributing Guide](CONTRIBUTING.md) before submitting a Pull Request.
- Use our [Issue Templates](.github/ISSUE_TEMPLATE/) to report bugs or request features.
- For security disclosures, see our [Security Policy](SECURITY.md).

---

## 📄 License

Distributed under the **MIT License**. See [LICENSE](LICENSE) for more details.
