# Prueba de drivers de Firebird (fase 0)

Programa aislado que comprueba drivers de Firebird en Rust puro (sin `fbclient`)
con la lista de la fase 0 de `docs/FIREBIRD_PLAN.md`: `rsfbclient` con la feature
`pure_rust` (candidato principal), `firebirust` y `sqlx-firebirdsql` (comparación).
No forma parte de la app; se borra cuando exista el backend real de Firebird.

```bash
docker run -d --name fb5 -p 3050:3050 -e FIREBIRD_ROOT_PASSWORD=masterkey \
  -e FIREBIRD_USER=pyro -e FIREBIRD_PASSWORD=PyroPass1 -e FIREBIRD_DATABASE=pyro.fdb \
  -e FIREBIRD_DATABASE_DEFAULT_CHARSET=UTF8 firebirdsql/firebird:5
# Base heredada WIN1252 (opcional)
docker exec -i fb5 /opt/firebird/bin/isql -user SYSDBA -password masterkey -ch UTF8 -q < setup.sql
docker exec fb5 chown firebird:firebird /var/lib/firebird/data/legacy.fdb
PYRO_TEST_FB_LEGACY_DB=/var/lib/firebird/data/legacy.fdb cargo run --release
```

Variables: `PYRO_TEST_FB_HOST` (localhost), `PYRO_TEST_FB_PORT` (3050),
`PYRO_TEST_FB_DB` (/var/lib/firebird/data/pyro.fdb), `PYRO_TEST_FB_USER` / `PYRO_TEST_FB_PASS`.
Firebird 4: el mismo comando con `firebirdsql/firebird:4` en otro puerto.

Usa rsfbclient del fork `cgarciagl/rsfbclient` (rama `pyrostudio-master`) con
`[patch.crates-io]`: con ChaCha, plan de ejecución y conexión usable tras un
error de decodificación. Con rsfbclient 0.30.0 de crates.io, un servidor sin
Arc4 (`-e FIREBIRD_CONF_WireCryptPlugin=ChaCha64,ChaCha`) rechaza la conexión.
