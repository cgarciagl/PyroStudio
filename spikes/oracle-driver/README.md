# Prueba del driver de Oracle (fase 0)

Programa aislado que comprueba el crate [`oracledb`](https://docs.rs/crate/oracledb/latest)
(Rust puro, sin Instant Client) con la lista de la fase 0 de `docs/ORACLE_PLAN.md`.
No forma parte de la app; se borra cuando exista el backend real de Oracle.

```bash
docker run -d -p 1521:1521 -e ORACLE_PASSWORD=OraPass1 -e APP_USER=pyro \
  -e APP_USER_PASSWORD=PyroPass1 gvenzl/oracle-free:23-slim-faststart
PYRO_TEST_ORACLE_URL='pyro/PyroPass1@localhost:1521/FREEPDB1' cargo run
```

`ORACLE_SYSTEM_PASSWORD` (por defecto `OraPass1`) se usa solo para probar
`ALTER SYSTEM CANCEL SQL` desde otra sesión.
