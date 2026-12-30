<p align="center">
  <img src="public/logo.png" alt="Logo de PyroStudio" width="128" />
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
  <strong>🔥 Cliente Nativo y de Alto Rendimiento para MariaDB, MySQL, PostgreSQL, SQL Server, Oracle, Firebird, SQLite y DuckDB</strong>
  <br />
  <em>Construido con Tauri v2 (Rust) + React 19 (TypeScript & Tailwind CSS)</em>
  <br />
  <strong>Español</strong> · <a href="README.md">English</a>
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
  <a href="https://github.com/cgarciagl/PyroStudio/releases/latest"><img src="https://img.shields.io/github/v/release/cgarciagl/PyroStudio?style=for-the-badge&color=E85D04&label=Release" alt="Última versión" /></a>
  <img src="https://img.shields.io/badge/License-MIT-green?style=for-the-badge" alt="MIT License" />
</p>

<p align="center">
  <img src="docs/screenshots/editor-sql.png" alt="Editor SQL de PyroStudio con resultados de una consulta" width="900" />
</p>

---

## 📌 ¿Qué es PyroStudio?

**PyroStudio** es un cliente gráfico de escritorio diseñado específicamente para administradores de bases de datos (DBA) y desarrolladores de software que exigen velocidad instantánea, seguridad rigurosa de credenciales y diagnósticos avanzados para **MariaDB, MySQL, PostgreSQL, SQL Server, Oracle y Firebird**, además de archivos **SQLite y DuckDB**, sin la lentitud de herramientas tradicionales basadas en Electron o Java.

A diferencia de clientes genéricos, PyroStudio integra de forma nativa:
- **Túnel HTTP binario endurecido (PHP)** para servidores detrás de cortafuegos o WAFs estrictos.
- **Cancelación real de consultas fuera de banda** (`KILL QUERY`, `pg_cancel_backend`, `ALTER SYSTEM CANCEL SQL`) en conexiones directas y sobre túnel HTTP.
- **Safe Mode de defensa en profundidad** con análisis de sentencias potencialmente destructivas.
- **Cuadrícula Canvas por aceleración gráfica (60 FPS)** para explorar millones de celdas con edición in-place.
- **Importación y exportación Excel (`.xlsx`) / CSV por streaming** directo a disco sin límite interactivo de filas, además de **comparador de esquemas, comparación de datos y transferencias entre motores**.
- **Exploración de datos:** perfil de cada columna (distribución, nulos, atípicos), histograma, dispersión, violín, gráfica en el tiempo y correlaciones con un clic en tablas y resultados (se copian o guardan como imagen), una **tabla dinámica** que se arma arrastrando columnas, una lectura del perfil con IA que nunca envía filas, y **Abrir en Python** (un cuaderno de Jupyter con los datos listos en pandas). Las tablas grandes se leen por muestreo; la tabla dinámica suma todas las filas.
- **Análisis local:** SQL sobre archivos CSV, Parquet y JSON, cruzados con tablas de cualquiera de tus conexiones y guardados como una copia local que funciona sin conexión. Con DuckDB, incluido en la app.
- **Consultas desde el navegador:** la extensión [PyroStudio Bridge](https://github.com/cgarciagl/pyrostudio-bridge) para Chrome y Edge envía el SQL que selecciones en una página a una pestaña nueva, sin ejecutarlo.
- **Respaldo y restauración:** archivos `.sql` o carpetas comprimidas que se pueden verificar, con copias diferenciales e incrementales (MariaDB/MySQL), y respaldos programados con retención (MariaDB/MySQL y PostgreSQL). SQLite y Firebird usan sus formatos nativos, y DuckDB un archivo `.sql` o una copia de la base.
- **Herramientas de diagnóstico de rendimiento:** EXPLAIN visual, Asesor de Índices heurístico, visor de `slow_log` / `pg_stat_statements` y terminación interactiva de sesiones.
- **Workspaces por proyecto:** organiza y comparte conexiones y favoritos SQL por carpeta/equipo sin exponer contraseñas (ver [docs/WORKSPACES.md](docs/WORKSPACES.md)).
- **Generador de datasets de Ragnos:** clic derecho sobre una tabla para producir la spec de un dataset de [Ragnos](https://github.com/cgarciagl/Ragnos) (ver [Con Ragnos](#-con-ragnos)).
- **Interfaz y respuestas de IA en tres idiomas (Español / English / Português):** cambia de idioma en cualquier momento desde el recorrido inicial o en Configuración → Apariencia e idioma.

---

## 📸 Capturas de pantalla

> Capturas de la aplicación real con datos de ejemplo. Para explorarla sin configurar ningún servidor, abre la **base de demostración SQLite** incluida (botón *Probar la demo* en la pantalla de conexiones).

<p align="center">
  <img src="docs/screenshots/conexiones.png" alt="Conexiones guardadas en tarjetas" width="900" /><br />
  <b>Conexiones</b> — motor, dirección, ambiente y último uso en cada tarjeta; las más recientes van primero.
</p>

<table>
  <tr>
    <td width="50%"><img src="docs/screenshots/cuadricula-datos.png" alt="Cuadrícula de datos" /></td>
    <td width="50%"><img src="docs/screenshots/grafica-resultados.png" alt="Gráfica de resultados" /></td>
  </tr>
  <tr>
    <td><b>Cuadrícula Canvas</b> — navegación fluida por miles de filas, edición in-place y filtros.</td>
    <td><b>Gráficas al instante</b> — convierte cualquier tabla o resultado en histograma, dispersión, violín, barras, líneas o pastel con un clic.</td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/diagrama-er.png" alt="Diagrama entidad-relación" /></td>
    <td><img src="docs/screenshots/plan-explain-tema-claro.png" alt="Plan EXPLAIN en tema claro" /></td>
  </tr>
  <tr>
    <td><b>Diagrama ER</b> — tablas, vistas y relaciones generadas automáticamente; exportable.</td>
    <td><b>Plan EXPLAIN</b> — detecta <i>full table scans</i> y uso de índices (aquí en tema claro).</td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/estructura-tabla.png" alt="Estructura de tabla" /></td>
    <td><img src="docs/screenshots/paleta-comandos.png" alt="Paleta de comandos" /></td>
  </tr>
  <tr>
    <td><b>Diseño de estructura</b> — columnas, llaves y valores por defecto editables con vista previa del DDL.</td>
    <td><b>Paleta de comandos</b> (<code>Ctrl+P</code>) — cualquier acción, tabla o consulta a un teclazo.</td>
  </tr>
</table>

### 🔎 Exploración de datos

<table>
  <tr>
    <td width="50%"><img src="docs/screenshots/perfil-datos.png" alt="Perfil de cada columna de una tabla" /></td>
    <td width="50%"><img src="docs/screenshots/grafica-violin.png" alt="Gráfica de violín del total de pedidos por estado" /></td>
  </tr>
  <tr>
    <td><b>Perfil de columnas</b> — distribución, nulos, valores distintos, rango y atípicos de cada columna; un clic en una barra muestra sus filas.</td>
    <td><b>Gráficas desde cualquier tabla</b> — histograma, dispersión, violín y correlaciones, listas sin configurar nada; se copian o guardan como PNG.</td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/grafica-tiempo.png" alt="Total de pedidos en el tiempo" /></td>
    <td><img src="docs/screenshots/abrir-en-python.png" alt="Ventana Abrir en Python con la vista previa del cuaderno" /></td>
  </tr>
  <tr>
    <td><b>En el tiempo</b> — totales por día, semana, mes, trimestre o año, que el servidor suma con todas las filas.</td>
    <td><b>Abrir en Python</b> — un cuaderno de Jupyter con los datos listos en pandas; los datos personales se pueden enmascarar antes.</td>
  </tr>
  <tr>
    <td colspan="2"><img src="docs/screenshots/tabla-dinamica.png" alt="Tabla dinámica de ventas por categoría, ciudad y año" /></td>
  </tr>
  <tr>
    <td colspan="2"><b>Tabla dinámica</b> — arrastra columnas a filas, columnas y valores, como en Excel, sin escribir SQL; el servidor suma todas las filas y un clic en una cifra muestra las filas que la forman.</td>
  </tr>
  <tr>
    <td colspan="2"><img src="docs/screenshots/analisis-local.png" alt="SQL que cruza un archivo CSV con una tabla de MariaDB" /></td>
  </tr>
  <tr>
    <td colspan="2"><b>Análisis local</b> — cruza archivos CSV, Parquet y JSON con tablas de cualquier conexión, con SQL y en tu computadora; guárdalo todo como una copia que funciona sin conexión.</td>
  </tr>
</table>

### 🤖 Asistentes de Inteligencia Artificial

<table>
  <tr>
    <td width="50%"><img src="docs/screenshots/ia-generar-sql.png" alt="Asistente IA generando SQL desde lenguaje natural" /></td>
    <td width="50%"><img src="docs/screenshots/ia-agente-bd.png" alt="Agente de base de datos auditando un esquema" /></td>
  </tr>
  <tr>
    <td><b>Lenguaje natural → SQL</b> — describe los datos que necesitas y el asistente escribe la consulta con el esquema real; insértala o ejecútala con un clic.</td>
    <td><b>Agente de base de datos</b> — inspecciona tablas, índices, salud del servidor y planes <code>EXPLAIN</code> con herramientas propias, y entrega un diagnóstico con scripts listos para revisar (MariaDB/MySQL, PostgreSQL).</td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/ia-optimizar.png" alt="Asistente IA optimizando una consulta" /></td>
    <td><img src="docs/screenshots/ia-ajustes.png" alt="Ajustes de IA con proveedores y modo privado" /></td>
  </tr>
  <tr>
    <td><b>Explicar, optimizar, corregir y documentar</b> — acciones sobre la consulta del editor: reescrituras, índices sugeridos, casos de prueba y más.</td>
    <td><b>Tú eliges el modelo</b> — Gemini, OpenAI, Anthropic, OpenRouter, Ollama o cualquier endpoint compatible. El <b>Modo Privado</b> restringe la IA a modelos locales.</td>
  </tr>
</table>

> Las respuestas de IA de estas capturas son reales y vienen de modelos locales pequeños (Qwen 2.5 7B en Ollama, solo con CPU).

### 🩺 Diagnóstico y seguridad

<table>
  <tr>
    <td width="50%"><img src="docs/screenshots/panel-control.png" alt="Panel de control con métricas del motor en vivo" /></td>
    <td width="50%"><img src="docs/screenshots/asesor-indices.png" alt="Asesor de índices detectando índices redundantes" /></td>
  </tr>
  <tr>
    <td><b>Panel de control</b> — QPS, buffer pool, conexiones y esperas en vivo, más el espacio por tabla.</td>
    <td><b>Asesor de índices</b> — detecta índices redundantes y FKs sin índice, con el <code>ALTER TABLE</code> propuesto (nunca se ejecuta solo).</td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/inspector-bloqueos.png" alt="Inspector de bloqueos con árbol de contención" /></td>
    <td><img src="docs/screenshots/modo-seguro.png" alt="Modo Seguro interceptando un DELETE sin WHERE" /></td>
  </tr>
  <tr>
    <td><b>Inspector de bloqueos</b> — árbol de contención: quién bloquea a quién, con <code>KILL QUERY</code> / <code>KILL CONNECTION</code> a un clic.</td>
    <td><b>Modo Seguro</b> — intercepta sentencias destructivas, calcula el impacto con un <i>dry run</i> y exige confirmación explícita.</td>
  </tr>
</table>

### 🔄 Migración y transferencia entre conexiones

<p align="center">
  <img src="docs/screenshots/migracion-transferencia.png" alt="Asistente de migración y transferencia entre conexiones y motores" width="900" />
</p>

> **Asistente de migración (4 pasos)** — transfiere tablas (estructura, datos o ambos), vistas, rutinas, triggers y eventos entre diferentes bases de datos y conexiones registradas, con traducción automática de tipos y DDL entre **MariaDB/MySQL, PostgreSQL, SQL Server, Oracle, Firebird, SQLite y DuckDB**, vista previa SQL y progreso en tiempo real.

---

## 🧩 Con Ragnos

[Ragnos](https://github.com/cgarciagl/Ragnos) es un framework CRUD declarativo sobre CodeIgniter 4, del mismo autor, y PyroStudio es su herramienta de base de datos. Clic derecho sobre cualquier tabla → **Generar dataset Ragnos...**: PyroStudio lee la tabla (MariaDB/MySQL, PostgreSQL, SQL Server, Oracle, Firebird o SQLite) y escribe una **spec de dataset** (JSON, validada contra el schema de Ragnos). Ragnos la convierte en el controlador:

```bash
php spark ragnos:make --from-spec=productos.json             # crea el controlador
php spark ragnos:make --from-spec=productos.json --dry-run   # muestra el PHP sin escribir nada
```

PyroStudio no escribe PHP, así que el código generado siempre sigue tu versión de Ragnos. Los tipos, las reglas, los enums, los booleanos, las llaves foráneas (como `search`) y la clave autoincremental salen del esquema; antes de guardar editas etiquetas, grilla, orden, permisos y la entrada de menú. Si eliges la carpeta de tu proyecto, **Vista previa** y **Crear** ejecutan el comando desde el diálogo. La spec nunca lleva datos de conexión.

<table>
  <tr>
    <td width="50%"><img src="docs/screenshots/ragnos-dataset.png" alt="Diálogo Generar dataset Ragnos" /></td>
    <td width="50%"><img src="docs/screenshots/ragnos-resultado.png" alt="El dataset generado funcionando en Ragnos" /></td>
  </tr>
  <tr>
    <td align="center"><sub>Spec armada desde la tabla, validada mientras editas</sub></td>
    <td align="center"><sub>El dataset generado en la demo de Ragnos</sub></td>
  </tr>
  <tr>
    <td width="50%"><img src="docs/screenshots/ragnos-menu.png" alt="Generar dataset Ragnos en el menú contextual de la tabla" /></td>
    <td width="50%"><img src="docs/screenshots/ragnos-validacion.png" alt="Errores de validación con su ruta JSON" /></td>
  </tr>
  <tr>
    <td align="center"><sub>Clic derecho sobre cualquier tabla</sub></td>
    <td align="center"><sub>Cada error con su ruta; una spec inválida nunca se guarda</sub></td>
  </tr>
  <tr>
    <td colspan="2"><img src="docs/screenshots/ragnos-resultado-formulario.png" alt="Formulario del dataset generado en Ragnos" /></td>
  </tr>
  <tr>
    <td colspan="2" align="center"><sub>El formulario generado en Ragnos: etiquetas, búsqueda en la llave foránea y campos de dinero</sub></td>
  </tr>
</table>

Guía completa: [docs/RAGNOS.es.md](docs/RAGNOS.es.md). Requiere Ragnos 2.0 o posterior.

---

## 💻 Requisitos de Sistema y Compatibilidad

### Sistemas Operativos Compatibles
- **Windows:** Windows 10 (1809+) y Windows 11 (x64 / ARM64). Requiere *Microsoft Edge WebView2* (incluido por defecto en Windows 11 y Windows 10 actualizado).
- **macOS:** macOS 11 Big Sur, macOS 12 Monterey, macOS 13 Ventura, macOS 14 Sonoma o superior (Apple Silicon M1/M2/M3/M4 y arquitectura Intel x64).
- **Linux:** Ubuntu 22.04+, Debian 11+, Fedora 38+, Arch Linux. Requiere paquetes de WebKitGTK 4.1 (`libwebkit2gtk-4.1-0`).

### Versiones de Motores de Base de Datos Soportadas
- **MariaDB:** 10.3, 10.4, 10.5, 10.6, 10.11 LTS, 11.0, 11.4 LTS o superior.
- **MySQL:** 5.7, 8.0, 8.4 LTS, 9.0 o superior.
- **Percona Server / AWS Aurora MySQL:** Totalmente compatibles en capas de protocolo estándar.
- **SQLite:** archivos `.db`, `.sqlite`, `.sqlite3` y `.db3` (SQLite 3 empaquetado, sin dependencias del sistema), en local o mediante el túnel `tunnel/pyro_tunnel_sqlite.php`.
- **DuckDB:** archivos `.duckdb`, `.ddb` y `.db` (DuckDB 2.0.1 empaquetado, nada que instalar), en tu computadora.
- **PostgreSQL:** 13 o superior (probado con 16 y 17), en conexión directa, por SSH o mediante el túnel HTTP `tunnel/pyro_tunnel_pgsql.php`.
- **Oracle:** 12.2 o superior (probado con 21c XE y 23ai Free), en conexión directa, por SSH o mediante el túnel HTTP `tunnel/pyro_tunnel_oci.php`. No necesita Oracle Instant Client en conexiones directas o SSH.
- **SQL Server:** 2017 a 2025 (probado con 2022), en conexión directa, por SSH o mediante el túnel HTTP `tunnel/pyro_tunnel_mssql.php` (`pdo_sqlsrv`). No necesita driver ODBC en conexiones directas o SSH.
- **Firebird:** 4.0 y 5.0, dialecto SQL 3, en conexión directa, por SSH o mediante el túnel HTTP `tunnel/pyro_tunnel_fb.php` (`pdo_firebird`). Protocolo en Rust puro para conexiones directas o SSH (sin `fbclient`).

#### Matriz comparativa de motores

| Característica | MariaDB / MySQL | PostgreSQL | SQL Server | Oracle | SQLite | Firebird | DuckDB |
| :--- | :---: | :---: | :---: | :---: | :---: | :---: | :---: |
| Conexión TCP directa / archivo local | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Reenvío SSH | ✅ | ✅ | ✅ | ✅ | — | ✅ | — |
| Túnel HTTP (PHP) | ✅ | ✅ | ✅ *(`pdo_sqlsrv`)* | ✅ *(`oci8`)* | ✅ | ✅ *(`pdo_firebird`)* | — |
| TLS / SSL | ✅ | ✅ | ✅ | — *(SSH / TCPS vía túnel)* | — | ✅ *(WireCrypt)* | — |
| Cuadrícula y edición inline | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Diseñador de esquemas e índices | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ *(`.sql` o copia del archivo)* |
| Plan EXPLAIN | ✅ | ✅ *(+ ANALYZE)* | ✅ *(+ ANALYZE)* | ✅ *(+ ANALYZE)* | ✅ | ✅ *(nativo, sin ejecutar)* | ✅ |
| Respaldo y restauración | ✅ | ✅ | ✅ | ✅ | ✅ *(`VACUUM INTO`)* | ✅ *(`gbak`)* | ✅ *(`.sql` or file copy)* |
| Transferencia entre motores y comparación de datos | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Comparación de esquemas | ✅ | ✅ | ✅ | ✅ | — | — | — |
| Importación y exportación Excel (`.xlsx`) / CSV | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Perfil de datos, gráficas, tabla dinámica y Abrir en Python | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Análisis local y exportación a Parquet | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Herramientas de servidor *(panel, bloqueos, procesos, lentas)* | ✅ | ✅ | ✅ *(según permisos)* | ✅ *(permisos V$)* | — | ✅ *(MON$)* | — |
| Diagrama ER, asistente IA y datasets Ragnos | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ *(sin Ragnos)* |

### Soporte y Características de PostgreSQL
- **Esquemas como bases de datos:** el perfil de conexión elige la base de PostgreSQL y el explorador muestra sus esquemas; el `search_path` sigue al esquema seleccionado. Los esquemas se crean y se borran desde el explorador.
- **Edición y diseño:** edición en la rejilla (las tablas sin clave primaria se acotan a una fila con `ctid`; las columnas enum se editan con la lista de sus valores) y diseñador de esquemas con migraciones transaccionales (`ALTER COLUMN ... TYPE ... USING`, columnas identity, `COMMENT ON`).
- **Volcado, restauración y transferencia:** volcados `.sql` independientes del esquema que se restauran sin superusuario, también como perfiles programados con retención (con la app abierta y conectada), y transferencias con los demás motores.
- **Herramientas de servidor:** dashboard y monitor de salud (`pg_stat_database`), lista de procesos con cancelar/terminar, consultas lentas (`pg_stat_statements`), EXPLAIN visual y `EXPLAIN ANALYZE` (siempre se revierte, así que no deja cambios), inspector de bloqueos (`pg_blocking_pids`), VACUUM/ANALYZE/REINDEX, funciones, procedimientos, triggers, secuencias, roles y privilegios.
- **Asesor de índices, comparación de esquemas, datos de prueba y diagrama ER:** con sintaxis de PostgreSQL; también se dibujan las claves foráneas que apuntan a otro esquema.
- **Asistente de IA:** instrucciones y reglas de seguridad para el dialecto de PostgreSQL, con planes EXPLAIN en el contexto.
- **Túnel HTTP:** `pyro_tunnel_pgsql.php` requiere la extensión `pgsql` de PHP y tiene la misma seguridad que el túnel de MySQL.

<table>
  <tr>
    <td width="33%"><img src="docs/screenshots/postgres-rejilla-enum.png" alt="Rejilla de PostgreSQL editando una columna enum desde una lista" /></td>
    <td width="33%"><img src="docs/screenshots/postgres-diagrama-er.png" alt="Diagrama ER con una clave foránea hacia otro esquema" /></td>
    <td width="33%"><img src="docs/screenshots/postgres-explain-analyze.png" alt="EXPLAIN ANALYZE con filas estimadas y reales por nodo" /></td>
  </tr>
  <tr>
    <td align="center"><sub>Columnas enum con su lista de valores</sub></td>
    <td align="center"><sub>Diagrama ER entre esquemas</sub></td>
    <td align="center"><sub>EXPLAIN ANALYZE que se revierte</sub></td>
  </tr>
</table>

#### Pruébalo con Docker
`docs/demo/postgres/` trae un `docker-compose.yml` que levanta PostgreSQL 17 con una tienda pequeña repartida en dos esquemas (`shop` y `geo`), con enums, un trigger, una vista y unos miles de filas:

```bash
cd docs/demo/postgres
docker compose up -d   # o PYRO_DEMO_PORT=55432 docker compose up -d si el 5432 está ocupado
```

Después conéctate con host `localhost`, puerto `5432`, usuario `pyro`, contraseña `pyro` y base `pyrodemo`, y abre el esquema `shop`.

### Limitaciones de PostgreSQL
- Aún no disponibles: particiones, eventos (pg_cron) y respaldos por directorio o binlog.
- Por el túnel HTTP cada petición abre su propia conexión, así que el estado de sesión (tablas temporales, `SET`) no se conserva entre peticiones.

### Soporte y Características de Oracle
- **Esquemas como bases de datos:** el perfil de conexión elige el nombre del servicio (o lleva un descriptor de conexión completo) y el explorador muestra los esquemas; el autocompletado incluye los sinónimos.
- **Editor y EXPLAIN:** SQL y PL/SQL con separadores `/` al estilo SQL*Plus, `DBMS_OUTPUT`, errores de compilación de procedimientos, cancelar (requiere `ALTER SYSTEM`), árbol visual jerárquico de `EXPLAIN PLAN` desde `PLAN_TABLE` + `DBMS_XPLAN`, y telemetría de ejecución real (`/*+ GATHER_PLAN_STATISTICS */` + `DBMS_XPLAN.DISPLAY_CURSOR`) siempre con `ROLLBACK`.
- **Rejilla:** `NUMBER` exactos, `DATE` con hora, `TIMESTAMP WITH TIME ZONE` con su desfase, `RAW` en hexadecimal y edición de `CLOB`; `XMLType`, `LONG` y `SDO_GEOMETRY` son de solo lectura. Las tablas sin clave primaria se acotan a una fila con `ROWID`. Oracle guarda la cadena vacía como NULL, y los editores lo avisan.
- **Diseñador de esquemas, comparación y asesor de índices:** `MODIFY (...)`, columnas identity, `COMMENT ON`, llaves foráneas con `ON DELETE CASCADE`/`SET NULL`, índices `BITMAP` y por función, comparación de esquemas con DDL Oracle, asesor de índices y generador de datos de prueba. El DDL de Oracle no es transaccional: si un paso falla, PyroStudio dice cuántas sentencias ya se aplicaron.
- **Herramientas de servidor (con detección de permisos):** al conectar comprueba los privilegios en vistas `V$` y `SESSION_PRIVS` para habilitar solo las pantallas disponibles — dashboard y monitor de salud (`V$SYSSTAT`, `V$SGA`, `DBA_TABLESPACE_USAGE_METRICS`), lista de procesos (`V$SESSION` + `ALTER SYSTEM`), consultas lentas (`V$SQL`), inspector de bloqueos (`V$LOCK` + `V$TRANSACTION`), rutinas incluyendo **paquetes**, secuencias nativas (sin las de identity), mantenimiento (`DBMS_STATS`, `ALTER INDEX REBUILD`, `SHRINK SPACE`, `VALIDATE STRUCTURE`), particionado nativo, y usuarios/roles/privilegios.
- **Datasets de Ragnos, diagrama ER y asistente de IA** con los tipos, nombres y dialecto de Oracle.
- **Respaldo, restauración y transferencias:** volcado `.sql` en una sola transacción `READ ONLY` (secuencias, tablas `DBMS_METADATA`, datos `INSERT ALL` / bloques PL/SQL para `BLOB`, rutinas, paquetes, índices, FKs, comentarios, vistas, vistas materializadas y triggers), transferencias entre motores con adaptación de mayúsculas/minúsculas, comparación de datos e importación Excel/CSV.
- **Túnel HTTP:** `pyro_tunnel_oci.php` usa la extensión `oci8` de PHP (requiere Oracle Instant Client en el servidor web) con el mismo modelo de seguridad que `pyro_tunnel.php` y puerto `1521` por defecto.

<table>
  <tr>
    <td width="33%"><img src="docs/screenshots/oracle-paquete.png" alt="Especificación y cuerpo de un paquete de Oracle en el editor de rutinas" /></td>
    <td width="33%"><img src="docs/screenshots/oracle-panel-control.png" alt="Panel de control de Oracle con métricas de V$SYSSTAT" /></td>
    <td width="33%"><img src="docs/screenshots/oracle-diagrama-er.png" alt="Diagrama ER del esquema de demostración de Oracle" /></td>
  </tr>
  <tr>
    <td align="center"><sub>Paquetes, especificación y cuerpo</sub></td>
    <td align="center"><sub>Panel de control con vistas V$</sub></td>
    <td align="center"><sub>Diagrama ER de la tienda de demostración</sub></td>
  </tr>
</table>

#### Pruébalo con Docker
`docs/demo/oracle/` incluye un `docker-compose.yml` con `gvenzl/oracle-free:23-slim-faststart` y un esquema de tienda de ejemplo (tablas, PKs identity, particiones, secuencia, vista, función, paquete y trigger):

```bash
cd docs/demo/oracle
docker compose up -d   # o PYRO_DEMO_PORT=1522 docker compose up -d si el 1521 está ocupado
```

Conéctate con host `localhost`, puerto `1521`, usuario `pyro`, contraseña `pyro` y servicio `FREEPDB1` (o usuario `system`, contraseña `pyroadmin` para probar las herramientas DBA/`V$`).

### Limitaciones de Oracle
- Conexiones directas TLS (TCPS) aún no disponibles (usa túnel SSH o TCPS vía `pyro_tunnel_oci.php`).
- Los volcados omiten columnas `LONG`, `BFILE` y de tipos objeto (con un aviso), y la restauración nunca crea el esquema: en Oracle los esquemas son usuarios.
- Una columna existente no se puede convertir en identity (Oracle no lo permite): agrega una nueva.

### Soporte y Características de SQL Server
- **Esquemas como bases de datos:** el perfil de conexión elige la base y el explorador muestra sus esquemas; el selector sobre el árbol cambia a otra base del servidor.
- **Editor y planes:** T-SQL con lotes `GO` y mensajes de `PRINT`, cancelación, plan estimado y "Ejecutar con ANALYZE" (se revierte).
- **Edición y diseño:** edición en la rejilla (una fila a la vez en tablas sin clave), diseñador de esquemas con columnas `IDENTITY` y comentarios, índices, comparación de esquemas y asesor de índices.
- **Datasets de Ragnos:** `bit`, `nvarchar(max)`, `datetime2`, `money` y las tablas fuera de `dbo` se leen como los lee Ragnos.
- **Volcado, restauración y transferencia:** volcado `.sql` y restauración, transferencias con los demás motores, e importación y exportación de Excel/CSV.
- **Herramientas de servidor (según permisos):** panel, monitor de salud, procesos, inspector de bloqueos, consultas lentas, rutinas, secuencias, mantenimiento, y usuarios y roles.

<table>
  <tr>
    <td width="33%"><img src="docs/screenshots/sqlserver-rejilla.png" alt="Rejilla de SQL Server con el selector de base sobre el explorador" /></td>
    <td width="33%"><img src="docs/screenshots/sqlserver-panel-control.png" alt="Panel de control de SQL Server con el espacio por tabla" /></td>
    <td width="33%"><img src="docs/screenshots/sqlserver-ragnos.png" alt="Dataset de Ragnos generado desde una tabla de SQL Server" /></td>
  </tr>
  <tr>
    <td align="center"><sub>Explorador con selector de base</sub></td>
    <td align="center"><sub>Panel de control con espacio por tabla</sub></td>
    <td align="center"><sub>Dataset de Ragnos desde una tabla</sub></td>
  </tr>
</table>

#### Prueba SQL Server con Docker
`docs/demo/sqlserver/` levanta SQL Server 2022 (Developer Edition, sin tablas de ejemplo): ejecuta ahí `docker compose up -d` y conéctate con host `localhost`, puerto `1433`, usuario `sa` y contraseña `PyroPass1!`.

### Soporte y Características de Firebird
- **Una base por conexión:** el perfil lleva la ruta o el alias de la base en el servidor (Firebird 4.0 y 5.0, dialecto 3).
- **Edición y diseño:** editor de SQL y PSQL, edición en la rejilla, diseñador de esquemas, índices y comentarios. Las claves que llenan un generador y un trigger se reconocen como autoincrementales.
- **Datasets de Ragnos:** los nombres en mayúsculas, las claves con generador y trigger y los interruptores `SMALLINT CHECK (x IN (0, 1))` se leen como los lee Ragnos.
- **Plan de ejecución:** el plan nativo, que nunca ejecuta la sentencia.
- **Respaldo, restauración y transferencia:** respaldo y restauración con `gbak`, transferencias con los demás motores, e importación y exportación de Excel/CSV.
- **Herramientas de servidor:** panel, monitor de salud, procesos, inspector de bloqueos y consultas lentas (tablas `MON$`), rutinas, triggers, generadores, mantenimiento, y usuarios y roles.

<table>
  <tr>
    <td width="33%"><img src="docs/screenshots/firebird-rejilla.png" alt="Rejilla de Firebird con una columna BOOLEAN" /></td>
    <td width="33%"><img src="docs/screenshots/firebird-panel-control.png" alt="Panel de control de Firebird con las tablas MON$" /></td>
    <td width="33%"><img src="docs/screenshots/firebird-diagrama-er.png" alt="Diagrama ER de la tienda de demostración de Firebird" /></td>
  </tr>
  <tr>
    <td align="center"><sub>Rejilla de datos</sub></td>
    <td align="center"><sub>Panel de control con tablas MON$</sub></td>
    <td align="center"><sub>Diagrama ER de la tienda de demostración</sub></td>
  </tr>
</table>

#### Prueba Firebird con Docker
`docs/demo/firebird/` levanta Firebird 5 con una tienda pequeña (claves identity y por generador, triggers, una vista, un procedimiento y 240 pedidos): ejecuta ahí `docker compose up -d` y conéctate con host `localhost`, puerto `3050`, usuario `pyro`, contraseña `pyro` y base `/var/lib/firebird/data/pyro.fdb`.

### Soporte y Características de SQLite
- **Compatibilidad de motor:** Archivos SQLite 3 locales o remotos a través del túnel PHP `tunnel/pyro_tunnel_sqlite.php`.
- **Inspección y visualización:** Explorador de tablas, columnas, índices, claves foráneas, triggers y vistas.
- **Edición y rowid:** Las tablas sin clave primaria explícita se editan con seguridad mediante `rowid` (mostrado como primera columna identificadora).
- **Modificación de esquemas (DDL):** Reconstrucción transparente de tablas mediante el [procedimiento oficial de 12 pasos](https://www.sqlite.org/lang_altertable.html#otheralter) con previsualización del script SQL antes de su aplicación.
- **EXPLAIN QUERY PLAN:** Parser jerárquico integrado con representación en árbol y tabla para optimización de consultas SQLite.
- **Respaldo en caliente no bloqueante:** Copia de seguridad instantánea mediante `VACUUM INTO` sin bloquear transacciones de lectura concurrentes.
- **Importación y exportación Excel:** Soporte de dialecto SQLite (`INSERT OR IGNORE`, `ON CONFLICT DO UPDATE`, tipos nativos SQLite).
- **Asistente de IA sensible a SQLite:** Contexto de esquema e introspección directa sin dependencias de `information_schema`.
- **Safe Mode adaptado:** Clasificación de sentencias `PRAGMA` distinguiendo inspecciones de lectura de modificaciones de configuración.

### Limitaciones de SQLite
- Sin usuarios ni permisos, rutinas, eventos, secuencias, particiones, tablas temporales con versión, monitor de salud, lista de procesos ni comparación de esquemas: la interfaz oculta estas funciones mediante detección automática de capacidades (`ServerCapabilities`).
- Se utiliza una sola conexión de base de datos por archivo activo (para garantizar coherencia de sentencias `ATTACH`, tablas `TEMP` y `PRAGMA`), por lo que consultas de muy larga duración pueden ocupar la conexión hasta su finalización o cancelación.
- En conexiones a través del túnel HTTP cada petición abre el archivo de forma independiente (las sentencias `ATTACH` no persisten) y las consultas no admiten cancelación fuera de banda.

### Soporte y Características de DuckDB
- **Archivos como conexiones:** abre o crea archivos `.duckdb`; el explorador muestra sus esquemas, tablas, vistas, secuencias y triggers.
- **Edición y diseño:** edición en la rejilla (`rowid` en las tablas sin llave), listas, estructuras y mapas como texto, y un diseñador que reconstruye las tablas que DuckDB no puede alterar, en una sola transacción y con el SQL a la vista.
- **Respaldo, restauración y transferencia:** volcados `.sql` que se restauran en cualquier esquema, copias del archivo completo y transferencias con los demás motores.
- **Archivos ocupados:** DuckDB solo deja que un programa a la vez escriba en un archivo; si un cuaderno de Python lo tiene abierto, PyroStudio lo dice y explica qué hacer.

<table>
  <tr>
    <td width="33%"><img src="docs/screenshots/duckdb-rejilla.png" alt="Rejilla de DuckDB con columnas de listas y estructuras" /></td>
    <td width="33%"><img src="docs/screenshots/duckdb-plan.png" alt="Plan de DuckDB como árbol, con las filas de cada paso" /></td>
    <td width="33%"><img src="docs/screenshots/duckdb-respaldo.png" alt="Respaldo de DuckDB: archivo SQL o copia del archivo completo" /></td>
  </tr>
  <tr>
    <td align="center"><sub>Listas y estructuras, que se ven y se editan como texto</sub></td>
    <td align="center"><sub>Plan visual, paso a paso</sub></td>
    <td align="center"><sub>Respalda en <code>.sql</code> o copia el archivo completo</sub></td>
  </tr>
</table>

### Limitaciones de DuckDB
- Las relaciones no tienen acciones en cascada. En una fila a la que otras tablas apuntan, DuckDB no permite cambiar listas ni columnas únicas.
- Sin usuarios, rutinas, eventos, herramientas de servidor, respaldos programados, comparación de esquemas ni túneles.

---

## 📥 Instalación

### Descarga de Binarios Precompilados
Descarga el instalador o ejecutable para tu plataforma desde la sección oficial de [Releases de GitHub](https://github.com/cgarciagl/PyroStudio/releases):

- **Windows:** 
  - `Pyro-Studio_Setup.exe` (Instalador estándar NSIS)
  - `Pyro-Studio.msi` (Instalador corporativo para políticas de grupo / MDM)
  - `PyroStudio_vX.Y.Z_x64_portable.exe` (Ejecutable portable: no requiere instalación ni permisos de administrador)
    - Requiere **Microsoft Edge WebView2**, incluido en Windows 11 y casi siempre presente en Windows 10. Si la app no abre, instala el [WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/) o usa uno de los instaladores, que lo instalan automáticamente.
    - «Portable» se refiere a que no se instala: las conexiones, preferencias y credenciales cifradas se guardan en tu perfil de usuario y en el llavero de Windows, no junto al `.exe`.
- **macOS:**
  - `Pyro-Studio.dmg` (Binario universal: Apple Silicon e Intel. Arrastrar y soltar a la carpeta `Applications`)
- **Linux:**
  - `pyro-studio.AppImage` (Ejecutable portable: `chmod +x` y lanzar)
  - `pyro-studio_amd64.deb` (Instalación en Debian / Ubuntu: `sudo dpkg -i pyro-studio_amd64.deb`)

### Primera ejecución (binarios sin firma de código)
PyroStudio es software libre y sus binarios se generan automáticamente en GitHub Actions **sin certificado comercial de firma de código** (Authenticode en Windows / Apple Developer ID en macOS). Por eso el sistema operativo puede mostrar una advertencia la primera vez que abres un binario descargado de Internet; es normal y solo ocurre una vez.

- **macOS:** la app no está firmada ni notarizada por Apple, y macOS puede indicar que «está dañada» o que «no se puede verificar el desarrollador». Después de arrastrarla a `Applications`, ejecuta en Terminal:
  ```bash
  xattr -cr "/Applications/Pyro Studio.app"
  ```
  Como alternativa, intenta abrirla una vez y luego ve a **Ajustes del Sistema → Privacidad y seguridad** → **Abrir de todas formas** (en macOS 14 o anterior también sirve clic derecho → **Abrir**).
- **Windows:** si aparece SmartScreen («Windows protegió su PC»), pulsa **Más información** → **Ejecutar de todas formas**. También puedes desbloquear el archivo antes de abrirlo: clic derecho → **Propiedades** → marcar **Desbloquear** (o en PowerShell: `Unblock-File .\PyroStudio_*.exe`).
- **Linux (AppImage / `.deb` / `.rpm`):** Linux no muestra advertencias de firma. En AppImage solo dale permiso de ejecución con `chmod +x Pyro*.AppImage` (si no arranca en Ubuntu reciente, instala `libfuse2` o `libfuse2t64`).

---

## 🔌 Guía de Primera Conexión

Al iniciar PyroStudio, se presentará el gestor de perfiles de conexión:

1. **Crear Perfil:** Haz clic en **Nueva Conexión** y asigna un nombre reconocible (ej. `Producción Tienda`, `Desarrollo Local`).
2. **Seleccionar Entorno:** Elige entre `Local`, `Development`, `Staging` o `Production`.
   > [!IMPORTANT]
   > Las conexiones marcadas como **Production** activan automáticamente alertas visuales reforzadas en la cabecera y exigen confirmación en cualquier operación clasificada como potencialmente destructiva por Safe Mode.
3. **Tipo de Conexión:**
   - **TCP Directo:** Especifica Host, Puerto (por defecto `3306` en MariaDB/MySQL, `5432` en PostgreSQL, `1521` en Oracle, `1433` en SQL Server, `3050` en Firebird), Usuario, Contraseña y Base de Datos o nombre de servicio predeterminado.
   - **Reenvío SSH:** Conéctate a bases de datos aisladas en redes privadas a través de un host bastión SSH. El Host y el Puerto son los de la base, tal como los ve ese servidor.
   - **Túnel HTTP (PHP):** Para servidores compartidos o accesibles solo vía web. Sube `tunnel/pyro_tunnel.php` a tu servidor HTTP y proporciona la URL del túnel.
     El script es seguro por defecto: **exige un token** (`PYRO_TUNNEL_TOKEN`, mínimo 16 caracteres; sin él rechaza toda petición) y solo conecta a bases de datos en `localhost`.
     1. Pulsa **«Generar token»** en el campo «Token del túnel» y copia el bloque que aparece al servidor (`PYRO_TUNNEL_TOKEN=...` o `$tunnelToken = '...';`). Si lo pierdes, genera otro y actualízalo en ambos lados.
     2. Si la base de datos no está en el mismo servidor, añádela a `PYRO_TUNNEL_ALLOWED_DB_HOSTS` (separado por comas): host exacto (`db.miempresa.com`), subdominios (`*.miempresa.com`, sin el dominio raíz), CIDR (`10.0.0.0/8`) o `*` para cualquier host (mayor riesgo: quien tenga el token puede alcanzar toda la red del servidor). La lista sustituye a `localhost`, así que inclúyelo si lo necesitas. Los metadatos de la nube (`169.254.0.0/16`, Alibaba, Oracle, AWS IPv6) y otros rangos especiales están siempre bloqueados, también escritos como IPv6 con IPv4 embebida (NAT64, 6to4…), y los nombres se validan por la IP a la que resuelven.
     3. Solo se admiten los puertos `3306` y `3307`. Para otros, define `PYRO_TUNNEL_ALLOWED_DB_PORTS` (p. ej. `3306,3300-3310` o `*`); si no, la conexión falla con el error 218.
     4. Si la base de datos es remota, cifra el tramo túnel → base de datos con `PYRO_TUNNEL_DB_TLS=preferred` o `required` (por defecto `off`; PyroStudio avisa cuando ese tramo va sin cifrar). Sin `PYRO_TUNNEL_DB_TLS_CA` se cifra, pero no se verifica la identidad del servidor.
     5. Tras 5 tokens incorrectos desde una IP en 5 minutos, el túnel la bloquea temporalmente (HTTP 429). Desactívalo con `PYRO_TUNNEL_RATE_LIMIT=off`; detrás de un proxy inverso propio, define `PYRO_TUNNEL_TRUSTED_PROXY=1`.

     La tabla completa de variables `PYRO_TUNNEL_*` está en [SECURITY.md](SECURITY.md#variables-de-entorno).
4. **Seguridad TLS / SSL:**
   - Por defecto, PyroStudio valida certificados mediante la autoridad de certificación pública del sistema.
   - Puedes adjuntar una Autoridad Certificadora personalizada (`Custom CA Path`).
   - Deshabilitar la verificación TLS requiere una confirmación consciente para evitar ataques de Hombre en el Medio (MitM).
5. **SSH:** la primera vez que te conectas a un servidor, PyroStudio muestra la huella de su clave. Compárala con la que te dé el administrador y pulsa **Confiar y conectar** para guardarla.
6. **Probar y Conectar:** Haz clic en **Probar Conexión** para validar latencia y credenciales. La contraseña se guardará automáticamente en el almacén local cifrado con AES-256-GCM.

---

## 🛡️ Modo Seguro (Safe Mode) y Límites Técnicos

PyroStudio implementa un parser sintáctico de análisis de riesgo en `src-tauri/src/db/safe_mode.rs`:

- **Operaciones Críticas Clasificadas:**
  - `DELETE` o `UPDATE` sin cláusula `WHERE` (o con `WHERE` dentro de literales de texto).
  - `DROP TABLE`, `DROP DATABASE`, `DROP PROCEDURE`, `DROP TRIGGER`, `DROP INDEX`.
  - `TRUNCATE TABLE`.
  - Inyecciones multi-sentencia que oculten comandos destructivos tras un punto y coma.
- **Interacción:** El modal interactivo de confirmación exige escribir el nombre del objeto o aceptar expresamente el riesgo antes de transmitir la instrucción.
- **Límite Conocido de Seguridad:** *Safe Mode es una defensa adicional en profundidad para evitar despistes humanos, NO una garantía absoluta de seguridad ni un sustituto del principio de mínimo privilegio en el servidor de base de datos.* Se recomienda otorgar únicamente permisos de solo lectura (`SELECT`) a usuarios que no requieran alterar datos en producción.

---

## ⚡ Cancelación de Consultas Fuera de Banda

- En el editor SQL (`QueryEditorTab`), cada consulta ejecutada genera un identificador de rastreo único (`query_id`).
- Puedes cancelar consultas de larga duración en cualquier momento mediante el botón **Cancelar** o estableciendo un tiempo de espera (*Timeout*) configurable (5s, 10s, 30s, 60s, 120s o Sin Límite).
- La orden de cancelación se propaga al backend de Rust, emitiendo un `KILL QUERY` (MariaDB/MySQL), `pg_cancel_backend` (PostgreSQL) o `ALTER SYSTEM CANCEL SQL` (Oracle), y la cancelación nativa de SQL Server y Firebird, tanto en conexiones directas como a través del túnel HTTP cuando está soportado.

---

## ⌨️ Atajos de Teclado Principales

| Atajo (Windows / Linux) | Atajo (macOS) | Acción | Descripción |
| :--- | :--- | :--- | :--- |
| `Ctrl + P` | `⌘P` | **Paleta de Comandos** | Un solo buscador para tablas, consultas, herramientas y acciones |
| `Ctrl + K` | `⌘K` | **Búsqueda Inteligente** | Encuentra tablas y columnas por su significado, con IA |
| `Ctrl + Enter` | `⌘ + Enter` | **Ejecutar Consulta** | Ejecuta la sentencia bajo el cursor o la selección actual |
| `Ctrl + Shift + Enter` | `⌘ + Shift + Enter` | **EXPLAIN Plan** | Analiza el plan de ejecución de la consulta |
| `Ctrl + B` | `⌘B` | **Colapsar Sidebar** | Oculta o expande el panel lateral de exploración |
| `Ctrl + H` | `⌘H` | **Historial SQL** | Registro cronológico persistente de consultas |
| `Ctrl + S` | `⌘S` | **Favoritos / Snippets** | Catálogo de consultas frecuentes categorizadas |
| `Ctrl + ,` | `⌘,` | **Configuración** | Todos los ajustes y atajos, con su propio buscador |
| `F5` / `Ctrl + R` | `⌘R` | **Refrescar Esquema** | Recarga la lista de bases de datos y tablas |

---

## 🛠️ Desarrollo Local y Pruebas

### 1. Clonar el repositorio
```bash
git clone https://github.com/cgarciagl/PyroStudio.git
cd PyroStudio
```

### 2. Instalar dependencias del frontend
```bash
pnpm install
```

### 3. Ejecutar pruebas automatizadas
```bash
# Pruebas del Backend (Rust)
cargo test --manifest-path src-tauri/Cargo.toml

# Verificación de formato oficial
cargo fmt --check --manifest-path src-tauri/Cargo.toml

# Pruebas del Frontend (Vitest)
pnpm test
```

### 4. Ejecutar en entorno de desarrollo
```bash
pnpm run tauri:dev
```

### 5. Compilación para producción local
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
  # El bundle .app estará en: src-tauri/target/release/bundle/macos/Pyro Studio.app
  ```

---

## ❓ Preguntas Frecuentes y Solución de Problemas

#### 1. ¿Por qué no puedo editar celdas en una tabla específica?
Si la tabla **no tiene Clave Primaria (Primary Key)** definida, el comportamiento dependerá de tu configuración (`Ctrl+,` → Seguridad):
- **Modo Fila Completa (por defecto):** Trata todos los campos como criterio compuesto (`WHERE col1 <=> val1 AND ... LIMIT 1`), permitiendo la edición y eliminación segura.
- **Modo Estricto:** Bloquea la edición para proteger contra actualizaciones accidentales de filas duplicadas idénticas.

#### 2. Error `ERR_CONNECTION_REFUSED` al abrir el ejecutable
Si compilaste con `cargo build --release` directamente en la carpeta `src-tauri`, los archivos estáticos del frontend (`dist/`) no fueron incrustados en el binario. Debes compilar utilizando `pnpm run build` seguido de `pnpm run tauri:build`.

#### 3. Error `Access denied for user` al intentar cancelar o terminar procesos
Interrumpir consultas de otros usuarios o cerrar sesiones requiere el privilegio `PROCESS` o `SUPER` en MariaDB/MySQL, `pg_signal_backend` (o superusuario) en PostgreSQL, o `ALTER SYSTEM` en Oracle. Consulta con el administrador del servidor para obtener los permisos adecuados.

---

## 🤝 Contribuciones y Comunidad

Agradecemos cualquier contribución de código, documentación o reporte de errores:
- Consulta nuestra [Guía de Contribución](CONTRIBUTING.md) antes de enviar un Pull Request.
- Para reportar errores, utiliza nuestras [Plantillas de Issues](.github/ISSUE_TEMPLATE/).
- Para problemas de seguridad, consulta nuestra [Política de Seguridad](SECURITY.md).

---

## 📄 Licencia

Distribuido bajo la **Licencia MIT**. Consulta el archivo [LICENSE](LICENSE) para más detalles.
