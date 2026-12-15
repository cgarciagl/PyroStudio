# Prueba de drivers de SQL Server (fase 0)

Programa aislado que comprueba drivers de SQL Server en Rust puro (sin ODBC,
FreeTDS ni bibliotecas de Microsoft instaladas) con la lista de la fase 0 de
`docs/SQLSERVER_PLAN.md`: `mssql-tds` 0.5 (driver oficial de Microsoft) y
`tiberius` 0.13 (comunitario). No forma parte de la app; se borra cuando exista
el backend real de SQL Server.

```bash
docker run -d --name mssql22 -e ACCEPT_EULA=Y -e 'MSSQL_SA_PASSWORD=PyroPass1!' \
  -p 1433:1433 mcr.microsoft.com/mssql/server:2022-latest
docker exec -i mssql22 /opt/mssql-tools18/bin/sqlcmd -S localhost -U sa -P 'PyroPass1!' -C -b -i /dev/stdin < setup.sql
cargo run --release
```

SQL Server 2017 trae `sqlcmd` en `/opt/mssql-tools/bin`; 2025 en `/opt/mssql-tools18/bin`.

Variables: `PYRO_TEST_MSSQL_HOST` (localhost), `PYRO_TEST_MSSQL_PORT` (1433),
`PYRO_TEST_MSSQL_USER` / `PYRO_TEST_MSSQL_PASS` (`pyro` / `PyroPass1!`),
`PYRO_TEST_MSSQL_DB` (`pyro`), `PYRO_TEST_MSSQL_ONLY` (`tiberius` o `mssql-tds`).

Solo conexión, con otros transportes o con la cuenta de Windows (lo usa el job
de Windows del workflow):

```powershell
$env:PYRO_TEST_MSSQL_CONNECT_ONLY = '1'
$env:PYRO_TEST_MSSQL_AUTH = 'integrated'
$env:PYRO_TEST_MSSQL_DB = 'master'
$env:PYRO_TEST_MSSQL_SERVER = '(localdb)\MSSQLLocalDB'   # o localhost\SQLEXPRESS, np:\\.\pipe\sql\query, lpc:.
cargo run --release
```

`setup.sql` crea la base `pyro`, el login `pyro` (con `VIEW SERVER STATE` solo
para que la prueba lea su propio cifrado), una tabla con columnas `varchar` en
varias páginas de código (1252, 1251, 936, 932, 1253), un procedimiento con
`PRINT`, `OUTPUT` y `RETURN`, y una tabla de 200 000 filas.
