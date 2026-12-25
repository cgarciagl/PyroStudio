# Pruebas E2E con el binario real

Cada script maneja `src-tauri/target/debug/pyro-studio` con `tauri-driver` bajo Xvfb (Linux), guarda una captura por paso y termina con `PASS …` o `FAIL …`.

```bash
pnpm run tauri:build --debug --no-bundle
scripts/e2e/run-tauri-driver.sh scripts/e2e/<script>.mjs
```

Arranque `tauri-driver` con `XDG_DATA_HOME` y `XDG_CONFIG_HOME` vacíos para que la app empiece limpia.

| Script | Qué recorre | Datos |
| --- | --- | --- |
| `desktop-e2e.mjs` | Conexión a la demo, rejilla, lectura, `UPDATE`, mensaje de error y desconexión. Corre en el CI (job `desktop-e2e`) | La demo de SQLite |
| `firebird-e2e.mjs`, `oracle-e2e.mjs`, `sqlserver-e2e.mjs` | Conexión, explorador, rejilla, consulta y herramientas de cada motor | Demos de `docs/demo/` |
| `plans-e2e.mjs` | EXPLAIN de 12 consultas en tabla y árbol; `report.json` con el texto de cada plan. `PYRO_E2E_ENGINE=postgres\|mariadb\|sqlserver\|oracle\|sqlite` | `fixtures/plans-*.sql` |
| `explore-e2e.mjs` | Perfil de una tabla, filas detrás de un dato, histograma, dispersión, violín, gráfica en el tiempo (con `PYRO_E2E_DATE`), tabla dinámica (arrastrar con el ratón, promedio, copiar, filas de una cifra; sola con `PYRO_E2E_ONLY=pivot`), mapa de correlaciones, abrir el registro de un punto, copiar y guardar la imagen, Explicar con IA (contra un Ollama simulado que revisa lo enviado), ventana Abrir en Python y lo mismo sobre un resultado; imprime cuánto tarda cada paso. `PYRO_E2E_ENGINE=mariadb\|postgres\|sqlserver\|oracle\|firebird\|sqlite` | `PYRO_E2E_TABLE`, `PYRO_E2E_X`, `PYRO_E2E_Y` y `PYRO_E2E_GROUP` (por defecto `orders`). El mapa de correlaciones pide dos importes: si `PYRO_E2E_X` es la llave, pasa otra consulta en `PYRO_E2E_QUERY` |
| `local-analysis-e2e.mjs` | Análisis local: abrir un CSV sin conexión, traer una tabla y el resultado de una consulta, cruzarlos, exportar a Parquet, cancelar, guardar una copia, desconectar y volver a abrirla. Necesita algo que conteste los diálogos de archivo (vea el encabezado) | Tabla `clientes` en MariaDB y `ventas_2026.csv` en `PYRO_E2E_FILES` |
| `duckdb-e2e.mjs` | DuckDB como motor: archivo ocupado por otro programa, crear un archivo, script, listas y estructuras, editar celdas, índices y relaciones, plan, error con sugerencia, copia del archivo, volcado `.sql` y su restauración, cambio de diseño con referencias y transferencia a MariaDB. Necesita algo que conteste los diálogos de archivo | `PYRO_E2E_FILES` (carpeta), `PYRO_E2E_LOCKED` (un `.duckdb` abierto por otro proceso) y, para la transferencia, `PYRO_E2E_CONN` con una base vacía |
| `i18n-e2e.mjs` | Recorrido completo (formulario, explorador, visor, errores, EXPLAIN, todas las herramientas y ajustes, cambio de idioma en caliente) en inglés o portugués; falla con claves sin traducir o texto en otro idioma y avisa de etiquetas cortadas. `PYRO_E2E_LANG=en\|pt`, `PYRO_E2E_ENGINE=mariadb\|postgres\|sqlserver\|oracle\|firebird\|sqlite` | La tabla `PYRO_E2E_TABLE` (por defecto `customers`) |
| `sqlserver-diff-e2e.mjs` | «Ejecutar con ANALYZE» y diferencias de esquema `pyro_da → pyro_db` hasta dejarlos idénticos | `fixtures/plans-sqlserver.sql` y `fixtures/schema-diff-sqlserver.sql` (recárguelo antes de cada corrida) |

La conexión se pasa con `PYRO_E2E_CONN=usuario/clave@host:puerto/base` (en Oracle, el servicio). El protocolo de pruebas de usabilidad está en `USABILITY_TEST_PROTOCOL.md`.
