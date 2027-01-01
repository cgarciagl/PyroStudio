(() => {
  'use strict';

  const REPO = 'cgarciagl/PyroStudio';
  const FALLBACK_VERSION = 'v1.6.0';

  const TRANSLATIONS = {
    es: {
      pageTitle: 'PyroStudio — Cliente SQL nativo de alto rendimiento',
      'a11y.skip': 'Saltar al contenido',
      'a11y.toggleTheme': 'Cambiar tema',
      'nav.overview': 'Vista general',
      'nav.engines': 'Motores',
      'nav.features': 'Capacidades',
      'nav.security': 'Seguridad',
      'nav.download': 'Descargar',
      'hero.meta': 'Tauri v2 · Rust · Licencia MIT',
      'hero.title': 'El cliente SQL nativo para quienes trabajan en serio.',
      'hero.subtitle':
        'Velocidad instantánea en Rust para MariaDB, MySQL, PostgreSQL, SQL Server, Oracle, Firebird, SQLite y DuckDB. Sin el peso de Electron ni Java: grid Canvas a 60 FPS, tablas dinámicas, SQL sobre tus archivos CSV y Parquet, diagnósticos en vivo y asistentes de IA con modo privado.',
      'hero.ctaDownload': 'Descargar PyroStudio',
      'hero.ctaDownloadFor': 'Descargar para {os}',
      'hero.ctaGithub': 'Ver en GitHub',
      'specs.enginesLabel': 'Motores SQL',
      'specs.gridLabel': 'Grid de datos',
      'specs.vaultLabel': 'Cifrado local',
      'specs.platformsLabel': 'Plataformas',
      'tabs.editor': 'Editor SQL',
      'tabs.grid': 'Grid 60 FPS',
      'tabs.dashboard': 'Panel en vivo',
      'tabs.explain': 'Plan EXPLAIN',
      'tabs.er': 'Diagrama ER',
      'tabs.palette': 'Ctrl+P',
      'tabs.pivot': 'Tabla dinámica',
      'showcase.expand': 'Ampliar',
      'showcase.zoom': 'Ampliar captura',
      'showcase.editor':
        'Editor SQL con resaltado, autocompletado de esquema, cancelación out-of-band y errores explicados con palabras sencillas, con la corrección sugerida.',
      'showcase.grid':
        'Grid de datos acelerado por hardware (Canvas a 60 FPS) con edición inline, filtros visuales y claves primarias compuestas.',
      'showcase.dashboard':
        'Panel de control en vivo: QPS, aciertos del Buffer Pool, conexiones activas, bloqueos y desglose de almacenamiento por tabla.',
      'showcase.explain':
        'Plan EXPLAIN visual (mostrado en tema claro) para detectar full table scans, índices utilizados y costos de ejecución.',
      'showcase.er':
        'Diagrama Entidad-Relación generado automáticamente a partir de tus tablas, vistas y llaves foráneas, listo para exportar.',
      'showcase.palette':
        'Paleta de comandos (Ctrl+P) para abrir cualquier tabla, herramienta de servidor o consulta sin soltar el teclado.',
      'showcase.pivot':
        'Tabla dinámica: arrastra columnas a filas, columnas y valores, como en Excel. El servidor suma todas las filas de la tabla.',
      'engines.eyebrow': 'Arquitectura multimotor',
      'engines.title': 'Siete motores, una sola herramienta coherente.',
      'engines.lead':
        'Protocolos nativos en Rust, soporte directo por TCP, túnel SSH y túnel HTTP PHP endurecido para servidores tras cortafuegos estrictos. Sin instalar clientes pesados del fabricante.',
      'engines.mysqlDesc':
        'Soporte completo para MariaDB, MySQL, Percona y Aurora. Diagnósticos de rendimiento, slow_log, eventos, particiones y respaldo directo.',
      'engines.pgDesc':
        'Esquemas como bases de datos, edición segura vía ctid, enums nativos, EXPLAIN ANALYZE con rollback automático y pg_stat_statements.',
      'engines.oracleDesc':
        'Sin Oracle Instant Client en conexiones directas o SSH. Paquetes PL/SQL, vistas V$ sensibles a privilegios, DBMS_OUTPUT y edición por ROWID.',
      'engines.fbDesc':
        'Protocolo de red en Rust puro sin depender de fbclient. WireCrypt, tablas MON$, EXPLAIN nativo sin ejecución y respaldos con gbak.',
      'engines.mssqlDesc':
        'Sin driver ODBC en conexiones directas o SSH. T-SQL con lotes GO, columnas IDENTITY, plan estimado y real, usuarios y roles, y herramientas de servidor según tus permisos.',
      'engines.sqliteDesc':
        'Motor integrado sin dependencias externas, archivos locales o vía túnel HTTP. Reconstrucción DDL en 12 pasos, VACUUM INTO en caliente y demo integrada.',
      'engines.duckdbDesc':
        'Abre o crea archivos .duckdb sin instalar nada. Edita listas, estructuras y mapas, diseña tablas y pasa datos desde y hacia los demás motores.',
      'matrix.title': 'Matriz de capacidades por motor',
      'matrix.note': 'ServerCapabilities adapta la interfaz automáticamente',
      'matrix.colFeature': 'Capacidad',
      'matrix.r1': 'TCP directo / archivo local',
      'matrix.r2': 'Túnel SSH',
      'matrix.r3': 'Túnel HTTP (PHP)',
      'matrix.r4': 'Grid 60 FPS y edición inline',
      'matrix.r5': 'Plan EXPLAIN visual',
      'matrix.r6': 'Transferencia multimotor y Data Compare',
      'matrix.r7': 'Exportación/Importación Excel (.xlsx) y CSV',
      'matrix.r8': 'Herramientas de servidor (Panel, bloqueos, lentas)',
      'matrix.r9': 'Diagrama ER y Asistente de IA',
      'matrix.r10': 'Perfil, gráficas, tabla dinámica y Abrir en Python',
      'matrix.r11': 'Análisis local y exportación a Parquet',
      'workflows.eyebrow': 'Diseñado para el trabajo diario',
      'workflows.title': 'Precisión de IDE en cada etapa del ciclo de datos.',
      'wf1.title': 'Explora, edita y grafica sin fricción',
      'wf1.desc':
        'El grid de datos acelerado por hardware (Canvas a 60 FPS) mantiene fluidez sobre miles de registros tanto en modo tabla como en resultados de consultas. Edita en línea con soporte nativo para claves primarias compuestas, modo seguro de fila completa, previsualización exacta del SQL generado y exportación a Excel por streaming directo a disco.',
      'wf1.b1': 'Paridad total entre visor de tablas y resultados del editor SQL',
      'wf1.b2': 'Gráficas en un clic: histograma, dispersión, violín, barras, líneas y pastel',
      'wf1.b3': 'Diseñador de esquemas con vista previa de DDL en vivo',
      'wf1.b4': 'Paleta de comandos (Ctrl+P) para saltar a cualquier tabla o acción',
      'wf1.thumb1': 'Gráficas instantáneas',
      'wf1.thumb2': 'Diseñador de tablas',
      'wf1.shot1': 'Grid Canvas a 60 FPS con edición inline y filtros visuales.',
      'wf1.shot2': 'Convierte cualquier tabla o resultado SQL en una gráfica con un clic.',
      'wf1.shot3': 'Diseñador de estructura con vista previa de DDL antes de aplicar cambios.',
      'wfData.title': 'Entiende tus datos sin escribir SQL',
      'wfData.desc':
        'Abre cualquier tabla o resultado y mira de un vistazo qué contiene: distribución, nulos, valores distintos y atípicos de cada columna. Arma una tabla dinámica arrastrando columnas o sigue el análisis en Python con los datos ya listos.',
      'wfData.b1': 'Perfil de cada columna; un clic en una barra muestra sus filas',
      'wfData.b2':
        'Tabla dinámica que suma todas las filas en el servidor y se guarda en Excel, CSV o Parquet',
      'wfData.b3':
        'Histogramas, violín, correlaciones y totales en el tiempo, listos para copiar como imagen',
      'wfData.b4':
        'Abrir en Python: un cuaderno de Jupyter con los datos en pandas y los datos personales enmascarados si lo pides',
      'wfData.thumb1': 'Perfil de columnas',
      'wfData.thumb2': 'Gráfica de violín',
      'wfData.shot1':
        'Tabla dinámica de ventas por categoría, ciudad y año, armada arrastrando columnas.',
      'wfData.shot2': 'Perfil de cada columna: distribución, nulos, valores distintos y atípicos.',
      'wfData.shot3': 'Gráfica de violín del total de pedidos por estado.',
      'wfLocal.title': 'SQL sobre tus archivos, junto a tus tablas',
      'wfLocal.desc':
        'Análisis local consulta archivos CSV, Parquet y JSON con SQL y los cruza con tablas de cualquiera de tus conexiones, incluso de servidores distintos. Todo ocurre en tu computadora con DuckDB, que ya viene dentro de la app.',
      'wfLocal.b1': 'Los archivos se leen donde están y nunca se modifican',
      'wfLocal.b2': 'Copias locales en un solo archivo .duckdb para seguir trabajando sin conexión',
      'wfLocal.b3': 'Exporta tablas y resultados a Parquet, además de Excel y CSV',
      'wfLocal.b4': 'DuckDB también es un motor más: conecta, edita y diseña tus archivos .duckdb',
      'wfLocal.thumb1': 'Archivos DuckDB',
      'wfLocal.thumb2': 'Abrir en Python',
      'wfLocal.shot1': 'Una consulta que cruza un archivo CSV con una tabla de MariaDB.',
      'wfLocal.shot2': 'Una base DuckDB abierta como cualquier otra conexión.',
      'wfLocal.shot3': 'Abrir en Python con la vista previa del cuaderno de Jupyter.',
      'wf2.title': 'Diagnóstico de rendimiento en tiempo real',
      'wf2.desc':
        'Detecta cuellos de botella antes de que afecten a producción. Inspecciona QPS, aciertos del Buffer Pool, conexiones activas y contención de bloqueos en vivo, analiza planes EXPLAIN visuales y recibe propuestas de índices basadas en heurísticas reales — nunca ejecutadas automáticamente.',
      'wf2.b1': 'Inspector de bloqueos con árbol de contención y KILL QUERY / KILL CONNECTION',
      'wf2.b2': 'Asesor de índices: detecta índices redundantes y FKs sin índice',
      'wf2.b3': 'Visor de consultas lentas (slow_log, pg_stat_statements, V$SQL)',
      'wf2.b4': 'EXPLAIN ANALYZE con rollback automático en PostgreSQL, SQL Server y Oracle',
      'wf2.thumb1': 'Asesor de índices',
      'wf2.thumb2': 'Inspector de bloqueos',
      'wf2.shot1': 'Panel de control con métricas del motor y consumo de almacenamiento en vivo.',
      'wf2.shot2': 'Asesor de índices detectando índices redundantes y llaves foráneas sin índice.',
      'wf2.shot3': 'Inspector de bloqueos con árbol de contención y terminación de sesiones.',
      'wf3.title': 'IA con tu esquema real y modo privado local',
      'wf3.desc':
        'Genera SQL desde lenguaje natural, optimiza consultas lentas o lanza el Agente de BD de solo lectura para auditar tablas, índices, salud del servidor y planes EXPLAIN con informes y scripts revisables. Usa tu propio proveedor o restringe todo a modelos locales con Ollama.',
      'wf3.b1': 'Agente de BD con herramientas de solo lectura para auditorías completas',
      'wf3.b2': 'Acciones en un clic: Explicar, Optimizar, Corregir y Documentar',
      'wf3.b3': 'Compatible con Gemini, OpenAI, Anthropic, OpenRouter y Ollama',
      'wf3.b4': 'Modo Privacidad: bloquea cualquier envío a la nube y opera 100 % en local',
      'wf3.thumb1': 'Lenguaje natural → SQL',
      'wf3.thumb2': 'Diagrama ER automático',
      'wf3.shot1': 'Agente de BD auditando tablas, índices y salud con herramientas de solo lectura.',
      'wf3.shot2': 'Asistente de IA generando consultas SQL usando tu esquema real.',
      'wf3.shot3': 'Diagrama Entidad-Relación interactivo generado desde el esquema.',
      'wf4.title': 'Migraciones multimotor, Schema Diff y Workspaces',
      'wf4.desc':
        'Transfiere tablas, vistas, rutinas, triggers y datos entre conexiones y motores distintos con traducción automática de tipos y DDL entre MariaDB/MySQL, PostgreSQL, SQL Server, Oracle, Firebird, SQLite y DuckDB. Comparte perfiles y consultas favoritas por carpeta de proyecto sin exponer nunca credenciales.',
      'wf4.b1': 'Asistente de migración en 4 pasos con vista previa SQL y progreso en vivo',
      'wf4.b2': 'Schema Diff y Data Compare entre entornos de desarrollo, staging y producción',
      'wf4.b3': 'Workspaces de proyecto listos para Git (sin secretos en el repositorio)',
      'wf4.b4': 'Generador de especificaciones de dataset para Ragnos (CodeIgniter 4)',
      'wf4.shot1': 'Asistente de migración en 4 pasos con traducción automática de DDL entre motores.',
      'security.eyebrow': 'Seguridad sin compromisos',
      'security.title': 'Construido para proteger entornos de producción.',
      'security.lead':
        'La seguridad no es un complemento en PyroStudio: las credenciales nunca tocan el frontend y cada sentencia de alto riesgo pasa por análisis sintáctico en Rust.',
      'sec1.title': 'Bóveda cifrada AES-256-GCM',
      'sec1.desc':
        'Las contraseñas jamás se guardan en localStorage ni viajan al WebView. La clave maestra reside en el llavero nativo del SO (Windows Credential Manager, macOS Keychain o Linux Secret Service).',
      'sec2.title': 'Modo Seguro con defensa en profundidad',
      'sec2.desc':
        'Intercepta DROP, TRUNCATE y DELETE/UPDATE sin cláusula WHERE, estima el impacto mediante dry-run y exige confirmación explícita. Las conexiones marcadas como Producción refuerzan las alertas visuales.',
      'sec3.title': 'Cancelación real out-of-band',
      'sec3.desc':
        'Detén consultas pesadas al instante con KILL QUERY, pg_cancel_backend o ALTER SYSTEM CANCEL SQL, incluso a través del túnel HTTP PHP, sin congelar la aplicación.',
      'sec4.title': 'Túnel HTTP PHP endurecido',
      'sec4.desc':
        'Acceso a servidores detrás de cortafuegos o WAF con token obligatorio, listas blancas de hosts y puertos, bloqueo de metadatos cloud (anti-SSRF), TLS opcional y limitación de tasa.',
      'sec.shotCaption':
        'Modo Seguro interceptando un DELETE sin WHERE antes de enviarlo al servidor.',
      'download.eyebrowPrefix': 'Versión estable · ',
      'download.title': 'Descarga PyroStudio para tu sistema.',
      'download.lead':
        'Gratuito y de código abierto bajo licencia MIT, en español, inglés y portugués. Incluye una base de datos SQLite de demostración integrada para probarlo sin configurar ningún servidor.',
      'dl.recommended': 'Recomendado',
      'dl.winSetup': 'Instalador NSIS (.exe)',
      'dl.winSetupDesc': 'Windows 10 / 11 (x64). Instalación estándar con actualizaciones automáticas.',
      'dl.winPortable': 'Ejecutable portátil (.exe)',
      'dl.winPortableDesc': 'Sin instalación ni permisos de administrador. Requiere WebView2.',
      'dl.winMsi': 'Paquete empresarial (.msi)',
      'dl.winMsiDesc': 'Despliegue corporativo mediante Group Policy o MDM.',
      'dl.macDmg': 'Imagen Universal (.dmg)',
      'dl.macDmgDesc': 'macOS 11 Big Sur o superior (M1/M2/M3/M4 e Intel x64). Arrastra a Aplicaciones.',
      'dl.linuxDebDesc': 'Ubuntu 22.04+, Debian 11+. Requiere WebKitGTK 4.1.',
      'dl.linuxAppImageDesc': 'Ejecutable autocontenido para cualquier distribución Linux x64.',
      'dl.linuxRpmDesc': 'Fedora 38+ y distribuciones basadas en RPM (x86_64).',
      'dl.unsignedTitle': 'Primer arranque (binarios sin firma comercial):',
      'dl.winNote':
        'Si aparece Windows SmartScreen, selecciona «Más información → Ejecutar de todas formas» o desbloquea el archivo desde Propiedades.',
      'dl.macNote':
        'Al no estar notarizada por Apple, ejecuta en Terminal después de arrastrarla a Aplicaciones:',
      'dl.linuxTipTitle': 'Para AppImage:',
      'dl.linuxNote': 'Marca el archivo como ejecutable antes de abrirlo:',
      'dl.copy': 'Copiar',
      'dl.copied': 'Copiado',
      'dl.allReleases': 'Ver todas las versiones, checksums SHA-256 y notas de lanzamiento en GitHub →',
      'ext.eyebrow': 'Extensiones para el navegador',
      'ext.title': 'Lleva tus consultas del navegador a PyroStudio.',
      'ext.lead':
        'Gratis en la Chrome Web Store, para Chrome y Edge. Las consultas se abren en una pestaña de PyroStudio y nunca se ejecutan solas.',
      'ext.bridgeDesc':
        'Selecciona SQL en cualquier página, haz clic derecho y envíalo a una pestaña nueva de PyroStudio.',
      'ext.ragnosDesc':
        'Panel de DevTools para aplicaciones Ragnos: módulos, campos, peticiones, permisos y consultas SQL, que también puedes enviar a PyroStudio.',
      'ext.install': 'Instalar desde la Chrome Web Store',
      'ext.note':
        'Para enviar consultas necesitas PyroStudio 2.0 o posterior, con la opción activada en Configuración > Editor SQL > Recibir consultas del navegador.',

      'footer.tagline':
        'Cliente SQL nativo y de alto rendimiento en Tauri v2 (Rust) + React 19. Código abierto bajo licencia MIT.',
      'footer.colProduct': 'Proyecto',
      'footer.releases': 'Lanzamientos',
      'footer.stats': 'Estadísticas',
      'footer.issues': 'Reportar un problema',
      'footer.colDocs': 'Documentación',
      'footer.security': 'Política de seguridad',
      'footer.contributing': 'Contribuir',
      'footer.colEcosystem': 'Ecosistema',
      'footer.ragnosGuide': 'Integración con Ragnos',
      'footer.license': 'Licencia MIT',
      'footer.builtWith': 'Hecho con Rust, Tauri v2 y obsesión por la velocidad.',
    },

    en: {
      pageTitle: 'PyroStudio — Native High-Performance SQL Client',
      'a11y.skip': 'Skip to content',
      'a11y.toggleTheme': 'Toggle theme',
      'nav.overview': 'Overview',
      'nav.engines': 'Engines',
      'nav.features': 'Capabilities',
      'nav.security': 'Security',
      'nav.download': 'Download',
      'hero.meta': 'Tauri v2 · Rust · MIT License',
      'hero.title': 'The native SQL client built for serious database work.',
      'hero.subtitle':
        'Instant Rust speed for MariaDB, MySQL, PostgreSQL, SQL Server, Oracle, Firebird, SQLite, and DuckDB. Without Electron or Java bloat: 60 FPS canvas grid, pivot tables, SQL over your CSV and Parquet files, live diagnostics, and privacy-first AI assistants.',
      'hero.ctaDownload': 'Download PyroStudio',
      'hero.ctaDownloadFor': 'Download for {os}',
      'hero.ctaGithub': 'View on GitHub',
      'specs.enginesLabel': 'SQL Engines',
      'specs.gridLabel': 'Data Grid',
      'specs.vaultLabel': 'Local Vault',
      'specs.platformsLabel': 'Platforms',
      'tabs.editor': 'SQL Editor',
      'tabs.grid': '60 FPS Grid',
      'tabs.dashboard': 'Live Dashboard',
      'tabs.explain': 'EXPLAIN Plan',
      'tabs.er': 'ER Diagram',
      'tabs.palette': 'Ctrl+P',
      'tabs.pivot': 'Pivot Table',
      'showcase.expand': 'Expand',
      'showcase.zoom': 'Expand screenshot',
      'showcase.editor':
        'SQL editor with syntax highlighting, schema-aware autocomplete, out-of-band cancellation, and errors explained in plain words with a suggested fix.',
      'showcase.grid':
        'Hardware-accelerated 60 FPS Canvas Data Grid with inline editing, visual filters, and composite primary key support.',
      'showcase.dashboard':
        'Live engine dashboard: QPS, buffer pool hit rate, active connections, lock waits, and per-table storage breakdown.',
      'showcase.explain':
        'Visual EXPLAIN plan (shown in light theme) spotting full table scans, index usage, and execution cost.',
      'showcase.er':
        'Automatically generated Entity-Relationship diagram of tables, views, and foreign keys, ready to export.',
      'showcase.palette':
        'Command Palette (Ctrl+P) to jump to any table, server tool, or query without leaving the keyboard.',
      'showcase.pivot':
        'Pivot table: drag columns to rows, columns, and values, just like in Excel. The server adds up every row in the table.',
      'engines.eyebrow': 'Multi-engine architecture',
      'engines.title': 'Seven engines, one cohesive workspace.',
      'engines.lead':
        'Native Rust wire protocols with Direct TCP, SSH tunneling, and a hardened PHP HTTP tunnel for servers behind strict firewalls. No heavyweight vendor clients required.',
      'engines.mysqlDesc':
        'Full support for MariaDB, MySQL, Percona, and Aurora. Live performance diagnostics, slow_log viewer, events, partitions, and direct backups.',
      'engines.pgDesc':
        'Schemas as databases, safe editing via ctid, native enum pickers, auto-rolled-back EXPLAIN ANALYZE, and pg_stat_statements.',
      'engines.oracleDesc':
        'No Oracle Instant Client needed for direct or SSH connections. PL/SQL packages, privilege-aware V$ views, DBMS_OUTPUT, and ROWID editing.',
      'engines.fbDesc':
        'Pure-Rust wire protocol without fbclient. WireCrypt encryption, MON$ server tools, non-executing native EXPLAIN, and gbak backups.',
      'engines.mssqlDesc':
        'No ODBC driver needed for direct or SSH connections. T-SQL with GO batches, IDENTITY columns, estimated and actual plans, users and roles, and permission-aware server tools.',
      'engines.sqliteDesc':
        'Bundled SQLite 3 with zero system dependencies, local files or HTTP tunnel. 12-step DDL rebuilds, hot VACUUM INTO backups, and built-in demo.',
      'engines.duckdbDesc':
        'Open or create .duckdb files with nothing to install. Edit lists, structs, and maps, design tables, and move data to and from every other engine.',
      'matrix.title': 'Engine feature matrix',
      'matrix.note': 'ServerCapabilities adapts the UI automatically',
      'matrix.colFeature': 'Capability',
      'matrix.r1': 'Direct TCP / local file',
      'matrix.r2': 'SSH tunnel',
      'matrix.r3': 'HTTP tunnel (PHP)',
      'matrix.r4': '60 FPS grid & inline editing',
      'matrix.r5': 'Visual EXPLAIN plan',
      'matrix.r6': 'Cross-engine transfer & Data Compare',
      'matrix.r7': 'Excel (.xlsx) & CSV streaming import/export',
      'matrix.r8': 'Server tools (Dashboard, locks, slow queries)',
      'matrix.r9': 'ER diagram & AI Assistant',
      'matrix.r10': 'Profile, charts, pivot table & Open in Python',
      'matrix.r11': 'Local analysis & Parquet export',
      'workflows.eyebrow': 'Built for daily engineering',
      'workflows.title': 'IDE-grade precision across your entire data workflow.',
      'wf1.title': 'Browse, edit, and chart without friction',
      'wf1.desc':
        'The hardware-accelerated 60 FPS Canvas Data Grid stays fluid across thousands of rows in both table view and query results. Edit inline with native composite PK support, safe full-row mode, exact SQL preview, and streaming Excel exports directly to disk.',
      'wf1.b1': 'Full parity between Table Viewer and SQL Editor result grids',
      'wf1.b2': 'One-click charts: histogram, scatter, violin, bar, line, and pie',
      'wf1.b3': 'Schema Designer with live DDL preview before applying changes',
      'wf1.b4': 'Command Palette (Ctrl+P) to jump to any table or action',
      'wf1.thumb1': 'Instant Charts',
      'wf1.thumb2': 'Schema Designer',
      'wf1.shot1': '60 FPS Canvas Data Grid with inline editing and visual filters.',
      'wf1.shot2': 'Turn any table or SQL result into a chart in one click.',
      'wf1.shot3': 'Schema Designer with editable columns, keys, and live DDL preview.',
      'wfData.title': 'Understand your data without writing SQL',
      'wfData.desc':
        'Open any table or result and see at a glance what it holds: distribution, nulls, distinct values, and outliers for every column. Build a pivot table by dragging columns, or continue the analysis in Python with the data ready to use.',
      'wfData.b1': 'A profile of every column; click a bar to see its rows',
      'wfData.b2':
        'Pivot tables that add up every row on the server and save to Excel, CSV, or Parquet',
      'wfData.b3':
        'Histograms, violins, correlations, and totals over time, ready to copy as images',
      'wfData.b4':
        'Open in Python: a Jupyter notebook with the data in pandas, with personal data masked if you ask',
      'wfData.thumb1': 'Column profile',
      'wfData.thumb2': 'Violin chart',
      'wfData.shot1':
        'Pivot table of sales by category, city, and year, built by dragging columns.',
      'wfData.shot2':
        'A profile of every column: distribution, nulls, distinct values, and outliers.',
      'wfData.shot3': 'Violin chart of order totals by status.',
      'wfLocal.title': 'SQL over your files, side by side with your tables',
      'wfLocal.desc':
        'Local analysis queries CSV, Parquet, and JSON files with SQL and joins them with tables from any of your connections, even from different servers. It all happens on your computer with DuckDB, built into the app.',
      'wfLocal.b1': 'Files are read where they are and never modified',
      'wfLocal.b2': 'Local copies in a single .duckdb file to keep working offline',
      'wfLocal.b3': 'Export tables and results to Parquet, as well as Excel and CSV',
      'wfLocal.b4': 'DuckDB is a full engine too: connect to, edit, and design your .duckdb files',
      'wfLocal.thumb1': 'DuckDB files',
      'wfLocal.thumb2': 'Open in Python',
      'wfLocal.shot1': 'A query that joins a CSV file with a MariaDB table.',
      'wfLocal.shot2': 'A DuckDB database open like any other connection.',
      'wfLocal.shot3': 'Open in Python with a preview of the Jupyter notebook.',
      'wf2.title': 'Real-time performance diagnostics',
      'wf2.desc':
        'Spot bottlenecks before they impact production. Monitor live QPS, buffer pool hit rate, active connections, and lock contention trees, inspect visual EXPLAIN plans, and review heuristic index proposals—never executed automatically.',
      'wf2.b1': 'Locks Inspector with contention tree and one-click KILL QUERY / KILL CONNECTION',
      'wf2.b2': 'Index Advisor catching redundant indexes and unindexed foreign keys',
      'wf2.b3': 'Slow queries viewer (slow_log, pg_stat_statements, V$SQL)',
      'wf2.b4': 'EXPLAIN ANALYZE rolled back automatically on PostgreSQL, SQL Server, and Oracle',
      'wf2.thumb1': 'Index Advisor',
      'wf2.thumb2': 'Locks Inspector',
      'wf2.shot1': 'Live engine dashboard with throughput metrics and per-table storage.',
      'wf2.shot2': 'Index Advisor flagging redundant indexes and missing FK indexes.',
      'wf2.shot3': 'Locks Inspector showing who blocks whom with instant cancellation.',
      'wf3.title': 'Schema-aware AI with local Privacy Mode',
      'wf3.desc':
        'Generate SQL from natural language, optimize slow queries, or run the read-only Database Agent to audit tables, indexes, server health, and EXPLAIN plans with reviewable scripts. Bring your own provider or lock everything to local Ollama models.',
      'wf3.b1': 'Read-only Database Agent for structured schema & health audits',
      'wf3.b2': 'One-click actions: Explain, Optimize, Fix, and Document',
      'wf3.b3': 'Supports Gemini, OpenAI, Anthropic, OpenRouter, and Ollama',
      'wf3.b4': 'Privacy Mode restricts AI strictly to local models—zero cloud calls',
      'wf3.thumb1': 'Natural Language → SQL',
      'wf3.thumb2': 'Automatic ER Diagram',
      'wf3.shot1': 'Database Agent auditing tables, indexes, and health with read-only tools.',
      'wf3.shot2': 'AI Assistant generating SQL using your actual database schema.',
      'wf3.shot3': 'Interactive Entity-Relationship diagram generated from your schema.',
      'wf4.title': 'Cross-engine migrations, Schema Diff & Workspaces',
      'wf4.desc':
        'Transfer tables, views, routines, triggers, and data across saved connections and different engines with automatic type and DDL translation between MariaDB/MySQL, PostgreSQL, SQL Server, Oracle, Firebird, SQLite, and DuckDB. Share connections and favorites per Git folder without ever leaking secrets.',
      'wf4.b1': '4-step Migration Wizard with SQL preview and live progress',
      'wf4.b2': 'Schema Diff and Data Compare across dev, staging, and production',
      'wf4.b3': 'Git-friendly Project Workspaces (secrets stay in your OS vault)',
      'wf4.b4': 'Built-in dataset spec generator for Ragnos (CodeIgniter 4)',
      'wf4.shot1': '4-step Migration Wizard with automatic cross-engine DDL translation.',
      'security.eyebrow': 'Uncompromising security',
      'security.title': 'Engineered to protect production databases.',
      'security.lead':
        'Security is foundational in PyroStudio: credentials never touch the frontend, and every high-risk statement passes through a Rust syntactic analyzer.',
      'sec1.title': 'AES-256-GCM Encrypted Vault',
      'sec1.desc':
        'Passwords are never stored in localStorage or serialized to the WebView. The master key lives in your native OS keychain (Windows Credential Manager, macOS Keychain, or Linux Secret Service).',
      'sec2.title': 'Defense-in-Depth Safe Mode',
      'sec2.desc':
        'Intercepts DROP, TRUNCATE, and DELETE/UPDATE without a WHERE clause, estimates impact via dry run, and requires explicit confirmation. Production connections enable reinforced visual warnings.',
      'sec3.title': 'True Out-of-Band Cancellation',
      'sec3.desc':
        'Stop runaway queries immediately via KILL QUERY, pg_cancel_backend, or ALTER SYSTEM CANCEL SQL—even through the PHP HTTP tunnel—without freezing the UI.',
      'sec4.title': 'Hardened PHP HTTP Tunnel',
      'sec4.desc':
        'Reach databases behind firewalls or WAFs with mandatory auth tokens, host/port allowlists, anti-SSRF cloud metadata blocking, optional TLS, and rate limiting.',
      'sec.shotCaption':
        'Safe Mode intercepting a DELETE without WHERE before it reaches the server.',
      'download.eyebrowPrefix': 'Stable release · ',
      'download.title': 'Download PyroStudio for your platform.',
      'download.lead':
        'Free and open source under the MIT License, in English, Spanish, and Portuguese. Includes a built-in SQLite demo database so you can explore right away with zero server setup.',
      'dl.recommended': 'Recommended',
      'dl.winSetup': 'NSIS Installer (.exe)',
      'dl.winSetupDesc': 'Windows 10 / 11 (x64). Standard installation with automatic updates.',
      'dl.winPortable': 'Portable Executable (.exe)',
      'dl.winPortableDesc': 'No installation or admin rights required. Requires WebView2.',
      'dl.winMsi': 'Enterprise Package (.msi)',
      'dl.winMsiDesc': 'Corporate deployment via Group Policy or MDM.',
      'dl.macDmg': 'Universal Image (.dmg)',
      'dl.macDmgDesc': 'macOS 11 Big Sur or newer (Apple Silicon & Intel x64). Drag to Applications.',
      'dl.linuxDebDesc': 'Ubuntu 22.04+, Debian 11+. Requires WebKitGTK 4.1.',
      'dl.linuxAppImageDesc': 'Self-contained portable executable for any Linux x64 distro.',
      'dl.linuxRpmDesc': 'Fedora 38+ and RPM-based distributions (x86_64).',
      'dl.unsignedTitle': 'First launch (unsigned open-source binaries):',
      'dl.winNote':
        'If Windows SmartScreen appears, click "More info → Run anyway", or unblock the file in Properties.',
      'dl.macNote':
        'Since the app is not notarized by Apple, run in Terminal after dragging to Applications:',
      'dl.linuxTipTitle': 'For AppImage:',
      'dl.linuxNote': 'Mark the file as executable before running:',
      'dl.copy': 'Copy',
      'dl.copied': 'Copied',
      'dl.allReleases': 'View all releases, SHA-256 checksums, and release notes on GitHub →',
      'ext.eyebrow': 'Browser extensions',
      'ext.title': 'Take queries from your browser to PyroStudio.',
      'ext.lead':
        'Free on the Chrome Web Store, for Chrome and Edge. Queries open in a PyroStudio tab and never run on their own.',
      'ext.bridgeDesc': 'Select SQL on any page, right-click it and send it to a new PyroStudio tab.',
      'ext.ragnosDesc':
        'DevTools panel for Ragnos applications: modules, fields, requests, permissions and SQL queries, which you can also send to PyroStudio.',
      'ext.install': 'Install from the Chrome Web Store',
      'ext.note':
        'Sending queries requires PyroStudio 2.0 or later, with the option turned on in Settings > SQL editor > Receive queries from the browser.',

      'footer.tagline':
        'Native, ultralight SQL client built with Tauri v2 (Rust) + React 19. Open source under the MIT License.',
      'footer.colProduct': 'Project',
      'footer.releases': 'Releases',
      'footer.stats': 'Download Analytics',
      'footer.issues': 'Report an issue',
      'footer.colDocs': 'Documentation',
      'footer.security': 'Security policy',
      'footer.contributing': 'Contributing',
      'footer.colEcosystem': 'Ecosystem',
      'footer.ragnosGuide': 'Ragnos integration',
      'footer.license': 'MIT License',
      'footer.builtWith': 'Built with Rust, Tauri v2, and an obsession for speed.',
    },

    pt: {
      pageTitle: 'PyroStudio — Cliente SQL nativo de alto desempenho',
      'a11y.skip': 'Pular para o conteúdo',
      'a11y.toggleTheme': 'Alternar tema',
      'nav.overview': 'Visão geral',
      'nav.engines': 'Motores',
      'nav.features': 'Recursos',
      'nav.security': 'Segurança',
      'nav.download': 'Baixar',
      'hero.meta': 'Tauri v2 · Rust · Licença MIT',
      'hero.title': 'O cliente SQL nativo para quem trabalha a sério.',
      'hero.subtitle':
        'Velocidade instantânea em Rust para MariaDB, MySQL, PostgreSQL, SQL Server, Oracle, Firebird, SQLite e DuckDB. Sem o peso do Electron ou Java: grid Canvas a 60 FPS, tabelas dinâmicas, SQL sobre seus arquivos CSV e Parquet, diagnósticos ao vivo e IA com modo privado.',
      'hero.ctaDownload': 'Baixar PyroStudio',
      'hero.ctaDownloadFor': 'Baixar para {os}',
      'hero.ctaGithub': 'Ver no GitHub',
      'specs.enginesLabel': 'Motores SQL',
      'specs.gridLabel': 'Grid de dados',
      'specs.vaultLabel': 'Cofre local',
      'specs.platformsLabel': 'Plataformas',
      'tabs.editor': 'Editor SQL',
      'tabs.grid': 'Grid 60 FPS',
      'tabs.dashboard': 'Painel ao vivo',
      'tabs.explain': 'Plano EXPLAIN',
      'tabs.er': 'Diagrama ER',
      'tabs.palette': 'Ctrl+P',
      'tabs.pivot': 'Tabela dinâmica',
      'showcase.expand': 'Ampliar',
      'showcase.zoom': 'Ampliar captura',
      'showcase.editor':
        'Editor SQL com destaque de sintaxe, autocompletar do esquema, cancelamento out-of-band e erros explicados com palavras simples, com a correção sugerida.',
      'showcase.grid':
        'Grid de dados acelerado por hardware (Canvas a 60 FPS) com edição inline, filtros visuais e chaves primárias compostas.',
      'showcase.dashboard':
        'Painel ao vivo: QPS, taxa de acerto do Buffer Pool, conexões ativas, bloqueios e uso de armazenamento por tabela.',
      'showcase.explain':
        'Plano EXPLAIN visual (exibido no tema claro) para detectar full table scans, uso de índices e custos de execução.',
      'showcase.er':
        'Diagrama Entidade-Relacionamento gerado automaticamente a partir de tabelas, views e chaves estrangeiras.',
      'showcase.palette':
        'Paleta de comandos (Ctrl+P) para acessar qualquer tabela, ferramenta do servidor ou consulta pelo teclado.',
      'showcase.pivot':
        'Tabela dinâmica: arraste colunas para linhas, colunas e valores, como no Excel. O servidor soma todas as linhas da tabela.',
      'engines.eyebrow': 'Arquitetura multimotor',
      'engines.title': 'Sete motores, uma única ferramenta coerente.',
      'engines.lead':
        'Protocolos nativos em Rust, conexão TCP direta, túnel SSH e túnel HTTP PHP endurecido para servidores atrás de firewalls rígidos. Sem instalar clientes pesados do fabricante.',
      'engines.mysqlDesc':
        'Suporte completo para MariaDB, MySQL, Percona e Aurora. Diagnósticos ao vivo, slow_log, eventos, partições e backup direto.',
      'engines.pgDesc':
        'Esquemas como bancos, edição segura via ctid, enums nativos, EXPLAIN ANALYZE com rollback automático e pg_stat_statements.',
      'engines.oracleDesc':
        'Sem Oracle Instant Client em conexões diretas ou SSH. Pacotes PL/SQL, views V$ sensíveis a privilégios, DBMS_OUTPUT e edição por ROWID.',
      'engines.fbDesc':
        'Protocolo de rede em Rust puro sem fbclient. WireCrypt, tabelas MON$, EXPLAIN nativo sem execução e backups com gbak.',
      'engines.mssqlDesc':
        'Sem driver ODBC em conexões diretas ou SSH. T-SQL com lotes GO, colunas IDENTITY, plano estimado e real, usuários e funções, e ferramentas de servidor conforme suas permissões.',
      'engines.sqliteDesc':
        'SQLite 3 embutido sem dependências externas, arquivos locais ou via túnel HTTP. Reconstrução DDL em 12 etapas, VACUUM INTO e demo integrada.',
      'engines.duckdbDesc':
        'Abra ou crie arquivos .duckdb sem instalar nada. Edite listas, structs e mapas, projete tabelas e transfira dados de e para os demais motores.',
      'matrix.title': 'Matriz de recursos por motor',
      'matrix.note': 'ServerCapabilities adapta a interface automaticamente',
      'matrix.colFeature': 'Recurso',
      'matrix.r1': 'TCP direto / arquivo local',
      'matrix.r2': 'Túnel SSH',
      'matrix.r3': 'Túnel HTTP (PHP)',
      'matrix.r4': 'Grid 60 FPS e edição inline',
      'matrix.r5': 'Plano EXPLAIN visual',
      'matrix.r6': 'Transferência multimotor e Data Compare',
      'matrix.r7': 'Importação/Exportação Excel (.xlsx) e CSV',
      'matrix.r8': 'Ferramentas de servidor (Painel, bloqueios, lentas)',
      'matrix.r9': 'Diagrama ER e Assistente de IA',
      'matrix.r10': 'Perfil, gráficos, tabela dinâmica e Abrir no Python',
      'matrix.r11': 'Análise local e exportação para Parquet',
      'workflows.eyebrow': 'Feito para o trabalho diário',
      'workflows.title': 'Precisão de IDE em cada etapa do ciclo de dados.',
      'wf1.title': 'Explore, edite e gere gráficos sem atrito',
      'wf1.desc':
        'O grid de dados acelerado por hardware (Canvas a 60 FPS) mantém fluidez sobre milhares de linhas tanto no modo tabela quanto nos resultados de consultas. Edite inline com chaves primárias compostas, modo seguro de linha completa, prévia SQL exata e exportação Excel via streaming direto para o disco.',
      'wf1.b1': 'Paridade total entre visualizador de tabelas e resultados do editor SQL',
      'wf1.b2': 'Gráficos em um clique: histograma, dispersão, violino, barras, linhas e pizza',
      'wf1.b3': 'Designer de esquema com prévia de DDL em tempo real',
      'wf1.b4': 'Paleta de comandos (Ctrl+P) para ir a qualquer tabela ou ação',
      'wf1.thumb1': 'Gráficos instantâneos',
      'wf1.thumb2': 'Designer de tabelas',
      'wf1.shot1': 'Grid Canvas a 60 FPS com edição inline e filtros visuais.',
      'wf1.shot2': 'Transforme qualquer tabela ou resultado SQL em um gráfico com um clique.',
      'wf1.shot3': 'Designer de estrutura com prévia de DDL antes de aplicar alterações.',
      'wfData.title': 'Entenda seus dados sem escrever SQL',
      'wfData.desc':
        'Abra qualquer tabela ou resultado e veja de relance o que há nele: distribuição, nulos, valores distintos e atípicos de cada coluna. Monte uma tabela dinâmica arrastando colunas ou continue a análise no Python com os dados já prontos.',
      'wfData.b1': 'Perfil de cada coluna; um clique em uma barra mostra suas linhas',
      'wfData.b2':
        'Tabela dinâmica que soma todas as linhas no servidor e é salva em Excel, CSV ou Parquet',
      'wfData.b3':
        'Histogramas, violino, correlações e totais ao longo do tempo, prontos para copiar como imagem',
      'wfData.b4':
        'Abrir no Python: um notebook do Jupyter com os dados em pandas e os dados pessoais mascarados se você pedir',
      'wfData.thumb1': 'Perfil das colunas',
      'wfData.thumb2': 'Gráfico de violino',
      'wfData.shot1':
        'Tabela dinâmica de vendas por categoria, cidade e ano, montada arrastando colunas.',
      'wfData.shot2': 'Perfil de cada coluna: distribuição, nulos, valores distintos e atípicos.',
      'wfData.shot3': 'Gráfico de violino do total de pedidos por status.',
      'wfLocal.title': 'SQL sobre seus arquivos, junto com suas tabelas',
      'wfLocal.desc':
        'A análise local consulta arquivos CSV, Parquet e JSON com SQL e os cruza com tabelas de qualquer uma das suas conexões, mesmo de servidores diferentes. Tudo acontece no seu computador com o DuckDB, que já vem no app.',
      'wfLocal.b1': 'Os arquivos são lidos onde estão e nunca são modificados',
      'wfLocal.b2':
        'Cópias locais em um único arquivo .duckdb para continuar trabalhando sem conexão',
      'wfLocal.b3': 'Exporte tabelas e resultados para Parquet, além de Excel e CSV',
      'wfLocal.b4':
        'O DuckDB também é um motor completo: conecte, edite e projete seus arquivos .duckdb',
      'wfLocal.thumb1': 'Arquivos DuckDB',
      'wfLocal.thumb2': 'Abrir no Python',
      'wfLocal.shot1': 'Uma consulta que cruza um arquivo CSV com uma tabela do MariaDB.',
      'wfLocal.shot2': 'Um banco DuckDB aberto como qualquer outra conexão.',
      'wfLocal.shot3': 'Abrir no Python com a prévia do notebook do Jupyter.',
      'wf2.title': 'Diagnóstico de desempenho em tempo real',
      'wf2.desc':
        'Detecte gargalos antes que afetem a produção. Monitore QPS, Buffer Pool, conexões ativas e árvore de bloqueios ao vivo, analise planos EXPLAIN visuais e revise sugestões heurísticas de índices — nunca executadas automaticamente.',
      'wf2.b1': 'Inspetor de bloqueios com árvore de contenção e KILL QUERY / KILL CONNECTION',
      'wf2.b2': 'Consultor de índices: detecta índices redundantes e FKs sem índice',
      'wf2.b3': 'Visualizador de consultas lentas (slow_log, pg_stat_statements, V$SQL)',
      'wf2.b4': 'EXPLAIN ANALYZE com rollback automático no PostgreSQL, SQL Server e Oracle',
      'wf2.thumb1': 'Consultor de índices',
      'wf2.thumb2': 'Inspetor de bloqueios',
      'wf2.shot1': 'Painel com métricas do motor e uso de armazenamento ao vivo.',
      'wf2.shot2': 'Consultor de índices detectando redundâncias e chaves estrangeiras sem índice.',
      'wf2.shot3': 'Inspetor de bloqueios mostrando quem bloqueia quem com cancelamento imediato.',
      'wf3.title': 'IA com seu esquema real e modo privado local',
      'wf3.desc':
        'Gere SQL a partir de linguagem natural, otimize consultas lentas ou execute o Agente de BD somente leitura para auditar tabelas, índices, saúde do servidor e planos EXPLAIN com scripts revisáveis. Use seu provedor ou restrinja tudo a modelos locais com Ollama.',
      'wf3.b1': 'Agente de BD com ferramentas somente leitura para auditorias completas',
      'wf3.b2': 'Ações em um clique: Explicar, Otimizar, Corrigir e Documentar',
      'wf3.b3': 'Compatível com Gemini, OpenAI, Anthropic, OpenRouter e Ollama',
      'wf3.b4': 'Modo Privacidade: bloqueia envios à nuvem e opera 100% localmente',
      'wf3.thumb1': 'Linguagem natural → SQL',
      'wf3.thumb2': 'Diagrama ER automático',
      'wf3.shot1': 'Agente de BD auditando tabelas, índices e saúde em modo somente leitura.',
      'wf3.shot2': 'Assistente de IA gerando consultas SQL com base no seu esquema real.',
      'wf3.shot3': 'Diagrama Entidade-Relacionamento interativo gerado do esquema.',
      'wf4.title': 'Migrações multimotor, Schema Diff e Workspaces',
      'wf4.desc':
        'Transfira tabelas, views, rotinas, triggers e dados entre conexões e motores diferentes com tradução automática de tipos e DDL entre MariaDB/MySQL, PostgreSQL, SQL Server, Oracle, Firebird, SQLite e DuckDB. Compartilhe perfis e favoritos por pasta de projeto sem expor credenciais.',
      'wf4.b1': 'Assistente de migração em 4 etapas com prévia SQL e progresso ao vivo',
      'wf4.b2': 'Schema Diff e Data Compare entre desenvolvimento, staging e produção',
      'wf4.b3': 'Workspaces de projeto prontos para Git (sem segredos no repositório)',
      'wf4.b4': 'Gerador de especificações de dataset para Ragnos (CodeIgniter 4)',
      'wf4.shot1': 'Assistente de migração em 4 etapas com tradução automática de DDL.',
      'security.eyebrow': 'Segurança sem concessões',
      'security.title': 'Construído para proteger bancos de produção.',
      'security.lead':
        'Segurança é base no PyroStudio: credenciais nunca chegam ao frontend e toda instrução de alto risco passa por análise sintática em Rust.',
      'sec1.title': 'Cofre criptografado AES-256-GCM',
      'sec1.desc':
        'Senhas jamais são salvas no localStorage ou enviadas ao WebView. A chave mestra fica no cofre nativo do sistema (Windows Credential Manager, macOS Keychain ou Linux Secret Service).',
      'sec2.title': 'Modo Seguro com defesa em profundidade',
      'sec2.desc':
        'Intercepta DROP, TRUNCATE e DELETE/UPDATE sem WHERE, estima o impacto via dry-run e exige confirmação explícita. Conexões marcadas como Produção reforçam os alertas visuais.',
      'sec3.title': 'Cancelamento real out-of-band',
      'sec3.desc':
        'Interrompa consultas pesadas instantaneamente com KILL QUERY, pg_cancel_backend ou ALTER SYSTEM CANCEL SQL, inclusive pelo túnel HTTP PHP, sem travar a interface.',
      'sec4.title': 'Túnel HTTP PHP endurecido',
      'sec4.desc':
        'Acesse servidores atrás de firewalls ou WAFs com token obrigatório, listas de hosts e portas permitidas, bloqueio anti-SSRF de metadados cloud, TLS opcional e limite de taxa.',
      'sec.shotCaption':
        'Modo Seguro interceptando um DELETE sem WHERE antes de enviá-lo ao servidor.',
      'download.eyebrowPrefix': 'Versão estável · ',
      'download.title': 'Baixe o PyroStudio para o seu sistema.',
      'download.lead':
        'Gratuito e de código aberto sob licença MIT, em português, espanhol e inglês. Inclui um banco SQLite de demonstração embutido para testar imediatamente sem configurar nenhum servidor.',
      'dl.recommended': 'Recomendado',
      'dl.winSetup': 'Instalador NSIS (.exe)',
      'dl.winSetupDesc': 'Windows 10 / 11 (x64). Instalação padrão com atualizações automáticas.',
      'dl.winPortable': 'Executável portátil (.exe)',
      'dl.winPortableDesc': 'Sem instalação ou privilégios de administrador. Requer WebView2.',
      'dl.winMsi': 'Pacote corporativo (.msi)',
      'dl.winMsiDesc': 'Implantação corporativa via Group Policy ou MDM.',
      'dl.macDmg': 'Imagem Universal (.dmg)',
      'dl.macDmgDesc': 'macOS 11 Big Sur ou superior (Apple Silicon e Intel x64). Arraste para Aplicativos.',
      'dl.linuxDebDesc': 'Ubuntu 22.04+, Debian 11+. Requer WebKitGTK 4.1.',
      'dl.linuxAppImageDesc': 'Executável portátil autocontido para qualquer distribuição Linux x64.',
      'dl.linuxRpmDesc': 'Fedora 38+ e distribuições baseadas em RPM (x86_64).',
      'dl.unsignedTitle': 'Primeira execução (binários sem assinatura comercial):',
      'dl.winNote':
        'Se o Windows SmartScreen aparecer, clique em "Mais informações → Executar assim mesmo" ou desbloqueie o arquivo nas Propriedades.',
      'dl.macNote':
        'Como o app não é notarizado pela Apple, execute no Terminal após arrastá-lo para Aplicativos:',
      'dl.linuxTipTitle': 'Para AppImage:',
      'dl.linuxNote': 'Marque o arquivo como executável antes de abrir:',
      'dl.copy': 'Copiar',
      'dl.copied': 'Copiado',
      'dl.allReleases': 'Ver todas as versões, checksums SHA-256 e notas de lançamento no GitHub →',
      'ext.eyebrow': 'Extensões para o navegador',
      'ext.title': 'Leve suas consultas do navegador para o PyroStudio.',
      'ext.lead':
        'Grátis na Chrome Web Store, para Chrome e Edge. As consultas abrem em uma aba do PyroStudio e nunca são executadas sozinhas.',
      'ext.bridgeDesc':
        'Selecione SQL em qualquer página, clique com o botão direito e envie para uma nova aba do PyroStudio.',
      'ext.ragnosDesc':
        'Painel de DevTools para aplicações Ragnos: módulos, campos, requisições, permissões e consultas SQL, que você também pode enviar ao PyroStudio.',
      'ext.install': 'Instalar pela Chrome Web Store',
      'ext.note':
        'Para enviar consultas você precisa do PyroStudio 2.0 ou posterior, com a opção ativada em Configurações > Editor SQL > Receber consultas do navegador.',

      'footer.tagline':
        'Cliente SQL nativo e de alto desempenho em Tauri v2 (Rust) + React 19. Código aberto sob licença MIT.',
      'footer.colProduct': 'Projeto',
      'footer.releases': 'Lançamentos',
      'footer.stats': 'Estatísticas',
      'footer.issues': 'Reportar um problema',
      'footer.colDocs': 'Documentação',
      'footer.security': 'Política de segurança',
      'footer.contributing': 'Contribuir',
      'footer.colEcosystem': 'Ecossistema',
      'footer.ragnosGuide': 'Integração com Ragnos',
      'footer.license': 'Licença MIT',
      'footer.builtWith': 'Feito com Rust, Tauri v2 e obsessão por velocidade.',
    },
  };

  let currentLang = detectInitialLang();
  let currentVersion = FALLBACK_VERSION;
  let activeShowcaseShot = 'editor-sql.png';
  let activeShowcaseCaptionKey = 'showcase.editor';
  let lastFocusedBeforeLightbox = null;

  function detectInitialLang() {
    try {
      const saved = localStorage.getItem('pyro-site-lang');
      if (saved && TRANSLATIONS[saved]) return saved;
    } catch (_) {}
    const nav = (navigator.language || 'es').toLowerCase();
    if (nav.startsWith('es')) return 'es';
    if (nav.startsWith('pt')) return 'pt';
    return 'en';
  }

  function detectOS() {
    const ua = (navigator.userAgent || '').toLowerCase();
    const platform = (navigator.platform || '').toLowerCase();
    if (platform.includes('mac') || ua.includes('mac os')) return 'macos';
    if (platform.includes('linux') || ua.includes('linux')) return 'linux';
    return 'windows';
  }

  function osDisplayName(os) {
    if (os === 'macos') return 'macOS';
    if (os === 'linux') return 'Linux';
    return 'Windows';
  }

  function shotFolderForLang(lang) {
    return lang === 'en' ? 'en' : 'es';
  }

  function t(key) {
    const dict = TRANSLATIONS[currentLang] || TRANSLATIONS.es;
    return dict[key] || TRANSLATIONS.es[key] || key;
  }

  function applyLanguage(lang) {
    if (!TRANSLATIONS[lang]) return;
    currentLang = lang;
    document.documentElement.lang = lang;
    document.title = t('pageTitle');

    try {
      localStorage.setItem('pyro-site-lang', lang);
    } catch (_) {}

    // Update language buttons
    document.querySelectorAll('.lang-btn').forEach((btn) => {
      btn.setAttribute('aria-pressed', String(btn.dataset.lang === lang));
    });

    // Update text nodes
    document.querySelectorAll('[data-i18n]').forEach((el) => {
      const key = el.getAttribute('data-i18n');
      if (key) el.textContent = t(key);
    });

    // Update title & aria-label attributes
    document.querySelectorAll('[data-i18n-title]').forEach((el) => {
      const key = el.getAttribute('data-i18n-title');
      if (key) el.setAttribute('title', t(key));
    });
    document.querySelectorAll('[data-i18n-aria-label]').forEach((el) => {
      const key = el.getAttribute('data-i18n-aria-label');
      if (key) el.setAttribute('aria-label', t(key));
    });

    // Update version eyebrow
    const dlEyebrow = document.getElementById('download-version-eyebrow');
    if (dlEyebrow) {
      dlEyebrow.textContent = `${t('download.eyebrowPrefix')}${currentVersion}`;
    }

    // Update Hero OS-specific CTA
    const detectedOs = detectOS();
    const heroDlLabel = document.getElementById('hero-download-label');
    if (heroDlLabel) {
      heroDlLabel.textContent = t('hero.ctaDownloadFor').replace('{os}', osDisplayName(detectedOs));
    }

    // Swap localized screenshots
    const folder = shotFolderForLang(lang);
    document.querySelectorAll('[data-i18n-shot]').forEach((img) => {
      const filename = img.getAttribute('data-i18n-shot');
      if (filename) {
        img.setAttribute('src', `assets/screenshots/${folder}/${filename}`);
      }
    });

    // Update active showcase image, alt & caption
    const showcaseImg = document.getElementById('showcase-image');
    const showcaseCaption = document.getElementById('showcase-caption');
    const captionText = t(activeShowcaseCaptionKey);
    if (showcaseImg) {
      showcaseImg.setAttribute('src', `assets/screenshots/${folder}/${activeShowcaseShot}`);
      showcaseImg.setAttribute('alt', captionText);
    }
    if (showcaseCaption) {
      showcaseCaption.textContent = captionText;
    }
  }

  function initThemeToggle() {
    const btn = document.getElementById('theme-toggle');
    if (!btn) return;
    btn.addEventListener('click', () => {
      const current = document.documentElement.getAttribute('data-theme') || 'dark';
      const next = current === 'dark' ? 'light' : 'dark';
      document.documentElement.setAttribute('data-theme', next);
      const metaTheme = document.querySelector('meta[name="theme-color"]');
      if (metaTheme) {
        metaTheme.setAttribute('content', next === 'dark' ? '#16181d' : '#eef0f3');
      }
      try {
        localStorage.setItem('pyro-site-theme', next);
      } catch (_) {}
    });
  }

  function initLanguageSwitcher() {
    document.querySelectorAll('.lang-btn').forEach((btn) => {
      btn.addEventListener('click', () => {
        const lang = btn.dataset.lang;
        if (lang) applyLanguage(lang);
      });
    });
  }

  function initMobileMenu() {
    const toggle = document.getElementById('mobile-menu-toggle');
    const drawer = document.getElementById('mobile-drawer');
    if (!toggle || !drawer) return;

    toggle.addEventListener('click', () => {
      const isOpen = !drawer.hidden;
      drawer.hidden = isOpen;
      toggle.setAttribute('aria-expanded', String(!isOpen));
    });

    drawer.querySelectorAll('a').forEach((link) => {
      link.addEventListener('click', () => {
        drawer.hidden = true;
        toggle.setAttribute('aria-expanded', 'false');
      });
    });
  }

  function initShowcaseTabs() {
    const tabs = Array.from(document.querySelectorAll('.showcase-tab'));
    const img = document.getElementById('showcase-image');
    const caption = document.getElementById('showcase-caption');
    const zoomBtn = document.getElementById('showcase-zoom-btn');

    if (!tabs.length || !img || !caption) return;

    function activateTab(tab) {
      tabs.forEach((item) => {
        const active = item === tab;
        item.classList.toggle('is-active', active);
        item.setAttribute('aria-selected', String(active));
      });

      const shot = tab.dataset.shot || 'editor-sql.png';
      const captionKey = tab.dataset.captionKey || 'showcase.editor';
      activeShowcaseShot = shot;
      activeShowcaseCaptionKey = captionKey;

      const folder = shotFolderForLang(currentLang);
      const nextSrc = `assets/screenshots/${folder}/${shot}`;
      const captionText = t(captionKey);
      caption.textContent = captionText;
      img.setAttribute('alt', captionText);

      if (img.getAttribute('src') !== nextSrc) {
        img.classList.add('is-fading');
        const loader = new Image();
        loader.onload = () => {
          img.setAttribute('src', nextSrc);
          img.classList.remove('is-fading');
        };
        loader.onerror = () => {
          img.setAttribute('src', nextSrc);
          img.classList.remove('is-fading');
        };
        loader.src = nextSrc;
      }
    }

    tabs.forEach((tab, idx) => {
      tab.addEventListener('click', () => activateTab(tab));
      tab.addEventListener('keydown', (e) => {
        if (e.key === 'ArrowRight') {
          e.preventDefault();
          const next = tabs[(idx + 1) % tabs.length];
          next.focus();
          activateTab(next);
        } else if (e.key === 'ArrowLeft') {
          e.preventDefault();
          const prev = tabs[(idx - 1 + tabs.length) % tabs.length];
          prev.focus();
          activateTab(prev);
        }
      });
    });

    const openCurrentShowcase = () => {
      openLightbox(img.getAttribute('src'), t(activeShowcaseCaptionKey));
    };

    img.addEventListener('click', openCurrentShowcase);
    if (zoomBtn) zoomBtn.addEventListener('click', openCurrentShowcase);
  }

  function openLightbox(src, captionText) {
    const modal = document.getElementById('lightbox');
    const modalImg = document.getElementById('lightbox-img');
    const modalCap = document.getElementById('lightbox-caption');
    const closeBtn = document.getElementById('lightbox-close-btn');
    if (!modal || !modalImg || !modalCap) return;

    lastFocusedBeforeLightbox = document.activeElement;
    modalImg.setAttribute('src', src);
    modalImg.setAttribute('alt', captionText || 'PyroStudio screenshot');
    modalCap.textContent = captionText || '';
    modal.hidden = false;
    document.body.style.overflow = 'hidden';
    if (closeBtn) closeBtn.focus();
  }

  function closeLightbox() {
    const modal = document.getElementById('lightbox');
    if (!modal || modal.hidden) return;
    modal.hidden = true;
    document.body.style.overflow = '';
    if (lastFocusedBeforeLightbox && typeof lastFocusedBeforeLightbox.focus === 'function') {
      lastFocusedBeforeLightbox.focus();
    }
  }

  function initLightbox() {
    document.querySelectorAll('[data-lightbox-shot]').forEach((btn) => {
      btn.addEventListener('click', () => {
        const shot = btn.getAttribute('data-lightbox-shot');
        const capKey = btn.getAttribute('data-lightbox-caption');
        const folder = shotFolderForLang(currentLang);
        openLightbox(`assets/screenshots/${folder}/${shot}`, capKey ? t(capKey) : '');
      });
    });

    document.querySelectorAll('[data-lightbox-close]').forEach((el) => {
      el.addEventListener('click', closeLightbox);
    });

    document.addEventListener('keydown', (e) => {
      if (e.key === 'Escape') closeLightbox();
    });
  }

  function selectOSTab(os) {
    document.querySelectorAll('.os-tab').forEach((tab) => {
      const active = tab.dataset.os === os;
      tab.classList.toggle('is-active', active);
      tab.setAttribute('aria-selected', String(active));
    });

    document.querySelectorAll('[data-os-panel]').forEach((panel) => {
      panel.hidden = panel.getAttribute('data-os-panel') !== os;
    });
  }

  function initOSTabs() {
    document.querySelectorAll('.os-tab').forEach((tab) => {
      tab.addEventListener('click', () => {
        if (tab.dataset.os) selectOSTab(tab.dataset.os);
      });
    });
    selectOSTab(detectOS());
  }

  function initCopyButtons() {
    document.querySelectorAll('[data-copy-target]').forEach((btn) => {
      btn.addEventListener('click', async () => {
        const targetId = btn.getAttribute('data-copy-target');
        const target = targetId ? document.getElementById(targetId) : null;
        if (!target) return;
        try {
          await navigator.clipboard.writeText(target.textContent || '');
          btn.textContent = t('dl.copied');
          setTimeout(() => {
            btn.textContent = t('dl.copy');
          }, 1800);
        } catch (_) {}
      });
    });
  }

  async function syncLatestRelease() {
    try {
      const res = await fetch(`https://api.github.com/repos/${REPO}/releases/latest`, {
        headers: { Accept: 'application/vnd.github+json' },
      });
      if (!res.ok) return;
      const data = await res.json();
      if (!data || !data.tag_name) return;

      currentVersion = data.tag_name;
      const heroTag = document.getElementById('hero-version-tag');
      if (heroTag) heroTag.textContent = currentVersion;

      const dlEyebrow = document.getElementById('download-version-eyebrow');
      if (dlEyebrow) {
        dlEyebrow.textContent = `${t('download.eyebrowPrefix')}${currentVersion}`;
      }

      if (Array.isArray(data.assets)) {
        document.querySelectorAll('[data-asset-match]').forEach((link) => {
          const suffix = link.getAttribute('data-asset-match');
          if (!suffix) return;
          const match = data.assets.find(
            (a) =>
              typeof a.name === 'string' &&
              a.name.endsWith(suffix) &&
              !a.name.endsWith('.sig') &&
              !a.name.endsWith('.sha256')
          );
          if (match && match.browser_download_url) {
            link.setAttribute('href', match.browser_download_url);
            const label = link.querySelector(`[data-asset-label="${suffix}"]`);
            if (label) label.textContent = match.name;
          }
        });
      }
    } catch (_) {
      // Silently keep static v1.6.0 fallback links
    }
  }

  function initFooterYear() {
    const el = document.getElementById('footer-year');
    if (el) el.textContent = String(new Date().getFullYear());
  }

  document.addEventListener('DOMContentLoaded', () => {
    initThemeToggle();
    initLanguageSwitcher();
    initMobileMenu();
    initShowcaseTabs();
    initLightbox();
    initOSTabs();
    initCopyButtons();
    initFooterYear();
    applyLanguage(currentLang);
    syncLatestRelease();
  });
})();
