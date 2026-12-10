# Auditoría técnica de PyroStudio — 2026

> **Fecha de corte:** 10 de diciembre de 2026  
> **Rama revisada:** `main`  
> **Versión declarada en `package.json`:** `1.6.0`  
> **Último commit observado durante esta revisión:** `c20affcb903083b3f26ca386024d446824375ed9`  
> **Tipo de auditoría:** revisión estática de código, configuración, documentación y workflows de GitHub Actions.

---

## 1. Resumen ejecutivo

PyroStudio ha evolucionado de un cliente centrado en MariaDB/MySQL a una aplicación de escritorio multi-motor con soporte para **MariaDB, MySQL, PostgreSQL, Oracle y SQLite**. La arquitectura combina Tauri 2 y Rust en el backend con React 19 y TypeScript en la interfaz.

La evaluación general es positiva: el proyecto muestra una separación razonable de responsabilidades, una estrategia explícita de capacidades por motor, controles de seguridad en varias capas y funcionalidades de administración que van más allá de un editor SQL convencional. La integración con Ragnos también aporta una diferenciación concreta.

El principal reto ya no es incorporar más motores o acumular funciones. Es demostrar y mantener la **corrección de las operaciones sobre datos**, especialmente en escenarios de migración, edición masiva, restauración, conexiones remotas y diferencias entre motores.

### Evaluación cualitativa

Las puntuaciones son una valoración técnica basada en los archivos inspeccionados. No representan benchmarks, pruebas de penetración ni una certificación de seguridad.

| Área | Evaluación | Comentario |
|---|---:|---|
| Arquitectura | 8.5/10 | Separación por motores y capacidades bien encaminada. |
| Soporte multi-motor | 8.5/10 | Cobertura amplia; conviene reforzar contratos y pruebas de paridad. |
| Seguridad | 8/10 | Buen enfoque de defensa en profundidad; quedan controles operativos por cerrar. |
| Pruebas y CI | 8.5/10 | Matriz de integración ambiciosa; falta completar cobertura E2E de escritorio y plataformas. |
| Migraciones e integridad | 8/10 | Funcionalidad valiosa y compleja; necesita pruebas adversariales y verificaciones posteriores. |
| UX/UI | 8/10 | Interfaz rica y moderna; requiere evaluación sistemática de accesibilidad y flujos completos. |
| Rendimiento | 7.5/10 | Buenas decisiones de streaming y grid; faltan mediciones reproducibles. |
| Distribución y releases | 8/10 | Flujo SemVer y publicación multiplataforma; firma del updater debe endurecerse. |
| Documentación | 7/10 | Buen volumen técnico, pero hay documentos históricos y metadatos desactualizados. |

### Dictamen

**PyroStudio tiene una base técnica sólida y una propuesta diferenciada.** La prioridad de ingeniería debería ser consolidar la confiabilidad del producto antes de ampliar su alcance funcional.

Distribución recomendada del esfuerzo para el siguiente ciclo:

- **50 %:** estabilidad, integridad de datos y pruebas.
- **25 %:** UX, accesibilidad y consistencia de interacción.
- **15 %:** rendimiento y observabilidad.
- **10 %:** funcionalidades nuevas.

No se recomienda incorporar otro motor de base de datos durante este ciclo.

---

## 2. Alcance, método y limitaciones

### 2.1 Áreas inspeccionadas

La revisión consideró, entre otros, los siguientes componentes:

- Manifiestos y configuración: `package.json`, `src-tauri/Cargo.toml`, `src-tauri/tauri.conf.json`.
- Arquitectura de motores: `db/engine.rs`, `db/backend.rs`, `db/features.rs`, `db/capabilities.rs`.
- Seguridad: bóveda de credenciales, Safe Mode, configuración CSP, túneles HTTP, permisos y documentación de seguridad.
- Motores: implementaciones y pruebas de MariaDB/MySQL, PostgreSQL, Oracle y SQLite.
- Transferencia, migración, restauración y comparación de datos.
- Interfaz: grid de datos, editor SQL y asistente de transferencia.
- Workflows de CI y releases.
- Documentación de arquitectura, Workspaces, PostgreSQL y Oracle.

### 2.2 Limitaciones

Esta auditoría es una revisión estática. Durante ella:

- No se ejecutaron compilaciones ni suites de pruebas.
- No se ejecutaron pruebas de penetración ni análisis dinámico.
- No se conectó la aplicación a servidores reales.
- No se realizaron benchmarks de rendimiento.
- No se ejecutó una sesión de usabilidad con usuarios.
- No se verificó la instalación y actualización de los paquetes generados.

Por tanto, no debe interpretarse como confirmación de que CI esté pasando, de que todos los motores funcionen en producción o de que no existan vulnerabilidades. Las recomendaciones que requieren ejecución se identifican como tales.

---

## 3. Fortalezas técnicas

### 3.1 Arquitectura multi-motor

La separación entre `DbEngine`, dialectos, introspección de esquemas, capacidades y backend es una decisión acertada. Permite representar diferencias entre motores sin forzar una falsa equivalencia entre sus funcionalidades.

La matriz de capacidades también es importante: la interfaz puede habilitar funciones según el motor y, cuando corresponde, según los privilegios disponibles en el servidor. Esto es especialmente relevante en Oracle y PostgreSQL.

**Recomendación:** conservar esta arquitectura. Antes de agregar nuevos motores, reforzar los contratos comunes y evitar que las particularidades de cada motor se filtren a capas que deberían ser agnósticas.

### 3.2 Seguridad y protección de credenciales

La implementación documentada incluye:

- Bóveda local cifrada con AES-256-GCM.
- Uso del llavero del sistema operativo para proteger la clave maestra, con mecanismo alternativo documentado.
- Exclusión de contraseñas y tokens de determinadas respuestas IPC mediante serialización.
- Validación de certificados TLS por defecto.
- CSP restrictiva y capacidades Tauri acotadas.
- Autorización de rutas de archivos mediante diálogos nativos.
- Túneles HTTP con token obligatorio, allowlist de destinos y puertos, controles contra DNS rebinding y bloqueos de direcciones sensibles.
- Safe Mode como defensa adicional frente a operaciones destructivas.

Es una estrategia de defensa en profundidad razonable.

**Criterio importante:** Safe Mode no sustituye los permisos del usuario de base de datos. Las conexiones de solo lectura y el principio de mínimo privilegio deben imponerse también en el servidor.

### 3.3 Migración y transferencia

La transferencia entre motores es una de las funciones con mayor valor diferencial. El proyecto contempla traducción de tipos y DDL, claves, restricciones, valores binarios, secuencias e identidades, además de progreso y previsualización.

La complejidad de esta función exige que el éxito no se mida solamente por la finalización del proceso. Debe medirse por la equivalencia de los datos y estructuras resultantes.

### 3.4 Experiencia de escritorio

La combinación de Tauri, React, CodeMirror y Glide Data Grid ofrece una base adecuada para una herramienta de administración de escritorio. El editor SQL, el grid editable, la paleta de comandos, los diagnósticos y la asistencia de IA conforman una experiencia más completa que la de un cliente SQL básico.

Los cambios recientes observados en el grid y en el copiloto muestran actividad en flujos de trabajo relevantes. Debe mantenerse el foco en que esas mejoras no introduzcan regresiones en selección, edición, descarte y persistencia de cambios.

### 3.5 Integración con Ragnos

La generación de especificaciones de datasets para Ragnos conecta dos proyectos con responsabilidades distintas: PyroStudio extrae y valida información del esquema; Ragnos genera el código de aplicación. Mantener esa separación evita acoplar PyroStudio a una versión concreta del framework y es una buena decisión de diseño.

---

## 4. Hallazgos identificados

Los siguientes hallazgos se basan en evidencia del código o la documentación inspeccionada. La prioridad indica el orden recomendado de atención, no necesariamente la severidad de una vulnerabilidad.

### PS-AUD-001 — Advertencia incorrecta para Oracle 12.1

- **Prioridad:** P2 — media.
- **Área:** compatibilidad Oracle.
- **Archivo:** `src-tauri/src/db/oracle/connect.rs`.
- **Estado:** defecto confirmado por inspección estática.

El código define `MINIMUM_MAJOR_VERSION = 12` y la advertencia se activa únicamente cuando la versión mayor es inferior a 12. Sin embargo, el texto indica que las versiones anteriores a 12.2 pueden presentar incompatibilidades.

Como consecuencia, Oracle 12.1 no genera advertencia, aunque el propio mensaje y la matriz de compatibilidad establecen 12.2 como mínimo.

**Corrección recomendada:**

1. Parsear la versión mayor y menor.
2. Comparar contra el mínimo 12.2.
3. Mantener el comportamiento para versiones que no puedan parsearse de forma confiable.
4. Agregar pruebas para 11g, 12.1, 12.2, 19c, 21c y 23ai.

**Criterio de aceptación:**

- Oracle 11.x y 12.1 generan advertencia.
- Oracle 12.2 y versiones posteriores compatibles no generan advertencia.
- Las versiones desconocidas no se clasifican erróneamente como compatibles sin una decisión explícita.

### PS-AUD-002 — Política de seguridad con versiones obsoletas

- **Prioridad:** P2 — media.
- **Área:** mantenimiento y comunicación de seguridad.
- **Archivo:** `SECURITY.md`.
- **Estado:** defecto documental confirmado.

La tabla de versiones soportadas todavía indica `0.1.x`, mientras que `package.json` declara la versión `1.6.0`.

Esto genera incertidumbre para usuarios e investigadores sobre qué versiones reciben correcciones de seguridad.

**Corrección recomendada:**

- Definir una política realista de soporte.
- Indicar claramente si se soporta solamente la versión estable más reciente o también una línea anterior.
- Documentar el canal privado de reporte y los tiempos de respuesta únicamente si pueden cumplirse.
- Actualizar los motores y sistemas afectados que deben incluirse en un reporte.

**Criterio de aceptación:**

- Ninguna versión obsoleta aparece como soportada por error.
- La política coincide con la práctica real de publicación y mantenimiento.

### PS-AUD-003 — Documentación histórica y metadatos de producto desactualizados

- **Prioridad:** P2 — media.
- **Área:** documentación y presentación del producto.
- **Archivos:** `docs/ORACLE_PLAN.md`, `docs/POSTGRESQL_PLAN.md`, `src-tauri/Cargo.toml`, `src-tauri/tauri.conf.json`.
- **Estado:** inconsistencia documental confirmada.

Los documentos de planificación de PostgreSQL y Oracle conservan secciones y diagramas que describen fases como pendientes, aunque el propio contenido registra posteriormente su implementación. Además, algunos metadatos de Cargo y Tauri todavía describen PyroStudio como un cliente MariaDB/MySQL, pese a que el README presenta el soporte multi-motor.

**Corrección recomendada:**

- Marcar los planes como documentos históricos o convertirlos en documentación de estado actual.
- Separar claramente lo implementado, lo parcial y lo pendiente.
- Actualizar `description`, `shortDescription` y otros metadatos del producto para reflejar el soporte actual.
- Revisar README, páginas de descarga y descripciones de releases para mantener una propuesta coherente.

**Criterio de aceptación:**

- No quedan fases ya implementadas presentadas como trabajo pendiente sin una nota histórica.
- Los metadatos visibles del producto mencionan correctamente MariaDB, MySQL, PostgreSQL, Oracle y SQLite.

### PS-AUD-004 — Firma del updater opcional en releases oficiales

- **Prioridad:** P1 — alta para distribución pública.
- **Área:** cadena de suministro y actualizaciones.
- **Archivos:** `.github/workflows/release.yml`, `src-tauri/tauri.conf.json`, `CONTRIBUTING.md`.
- **Estado:** riesgo condicional confirmado en configuración; impacto exacto pendiente de prueba.

La configuración del updater contiene una clave pública. Sin embargo, el workflow permite continuar cuando no está configurado el secreto `TAURI_SIGNING_PRIVATE_KEY`, y el propio workflow documenta que en ese caso el build continúa sin firmar.

Esto crea dos caminos de publicación: artefactos firmados y artefactos sin firma, aunque ambos puedan terminar en un release público. No se verificó durante esta auditoría el comportamiento exacto del updater ante cada variante; por ello, no se clasifica como vulnerabilidad confirmada.

**Corrección recomendada:**

- Exigir la clave privada para publicar releases oficiales.
- Si se necesitan builds de prueba sin firma, separarlos del flujo que publica actualizaciones para usuarios.
- Añadir una validación previa que falle antes de compilar si falta el secreto requerido.
- Verificar la firma y la actualización desde una versión instalada anterior en Windows, macOS y Linux.

**Criterio de aceptación:**

- Un release oficial no puede publicarse si falta la clave de firma.
- Los artefactos publicados incluyen sus firmas y metadatos esperados.
- Una instalación anterior puede validar y aplicar una actualización oficial.
- Los builds de prueba sin firma no se anuncian como actualizaciones oficiales.

### PS-AUD-005 — Cobertura E2E de escritorio incompleta

- **Prioridad:** P1 — alta para confiabilidad del producto.
- **Área:** calidad y regresiones.
- **Estado:** oportunidad de mejora respaldada por la documentación inspeccionada.

La cobertura de pruebas de backend y la matriz de CI son fortalezas. Sin embargo, la documentación de Oracle identifica como pendiente la ejecución E2E con el binario Tauri y herramientas como `tauri-driver` y `Xvfb`.

Las pruebas unitarias y de integración de backend no garantizan por sí solas que los flujos completos de escritorio funcionen correctamente.

**Corrección recomendada:**

Implementar recorridos E2E de alto valor:

1. Inicio de la aplicación y apertura del perfil de conexión.
2. Conexión y desconexión en cada motor soportado.
3. Ejecución de una consulta y visualización de resultados.
4. Edición de una celda, confirmación y descarte.
5. Transferencia de datos con verificación posterior.
6. Cancelación de una consulta.
7. Comportamiento ante pérdida de conexión y errores de permisos.

**Criterio de aceptación:**

- Los flujos críticos tienen pruebas automatizadas reproducibles.
- Los fallos de E2E se publican como evidencia en CI.
- Se mantiene una matriz acotada de pruebas reales en Windows y macOS, además de Linux.

---

## 5. Riesgos técnicos que requieren validación

Esta sección no afirma que existan defectos reproducibles. Identifica áreas donde la complejidad del producto justifica pruebas adicionales.

### 5.1 Contratos del backend multi-motor

La interfaz común `DatabaseBackend` contiene operaciones cuyo comportamiento predeterminado puede no ser equivalente entre motores. Por ejemplo, una implementación puede no soportar cancelación, transacciones o streaming de la misma manera que otra.

**Acciones:**

- Crear pruebas de contrato reutilizables para cada backend.
- Distinguir explícitamente entre una operación no soportada y una operación que falló.
- Evitar que un método predeterminado simule éxito cuando la operación no se ejecutó.
- Documentar las diferencias legítimas entre motores.

### 5.2 Integridad de migraciones

Diseñar una migración robusta requiere cubrir casos límite de tipos, precisión, valores nulos y restricciones.

La batería de pruebas debe incluir, como mínimo:

- `DECIMAL` y `NUMERIC` de alta precisión.
- `BIGINT` mayores que el entero seguro de JavaScript (`2^53 - 1`).
- BLOB y CLOB grandes.
- Diferencia entre `NULL`, cadena vacía y cero.
- Identidades, autoincrementos y secuencias.
- Claves compuestas.
- Claves foráneas circulares y dependencias entre tablas.
- Columnas con valores por defecto y expresiones específicas del motor.
- Interrupción de conexión durante una transferencia.
- Reintentos y reanudación.
- Reejecución de una operación sin duplicar datos.

**Verificación posterior obligatoria:**

- Comparar conteos de filas por tabla.
- Comparar valores en muestras deterministas o conjuntos completos cuando el tamaño lo permita.
- Comparar hashes de datos normalizados cuando sean apropiados.
- Verificar PK, FK, índices y secuencias.
- Presentar un resumen de discrepancias y no declarar éxito íntegro si solo se completó la copia.

### 5.3 Operaciones masivas y túneles HTTP

Los cambios recientes en el manejo de transacciones grandes y eliminaciones por lotes en el grid hacen especialmente importante probar los límites del túnel HTTP.

**Acciones:**

- Probar transferencias que excedan los tamaños habituales de petición y respuesta.
- Verificar límites de memoria y tiempo de ejecución de PHP.
- Simular desconexiones en cada etapa.
- Verificar que los lotes no dejen cambios parciales sin informar al usuario.
- Probar concurrencia y bloqueo de archivos temporales cuando aplique.

### 5.4 Permisos del agente de IA

La asistencia de IA y el agente de base de datos deben conservar una separación clara entre lectura, propuesta y ejecución.

**Acciones:**

- Mantener herramientas de inspección en modo de solo lectura por defecto.
- No confiar únicamente en el prompt para impedir operaciones destructivas.
- Requerir confirmación explícita para acciones con efectos persistentes.
- Utilizar usuarios de base de datos con permisos mínimos.
- Mostrar qué herramienta se ejecutará, sobre qué conexión y con qué impacto esperado.

### 5.5 Rendimiento

La presencia de un grid optimizado y operaciones de streaming no sustituye las mediciones.

**Acciones:**

- Definir datasets de referencia de distintos tamaños.
- Medir tiempo hasta la primera fila y tiempo total.
- Medir consumo máximo de memoria.
- Medir latencia de edición y desplazamiento del grid.
- Comparar conexión directa, SSH y túnel HTTP.
- Registrar resultados por sistema operativo y motor.

---

## 6. Revisión UX/UI

La interfaz ya reúne funcionalidades de alta complejidad. El riesgo principal es que la cantidad de herramientas incremente la carga cognitiva y dificulte descubrir las operaciones más frecuentes.

### Recomendaciones

1. **Jerarquía visual:** mantener claramente diferenciados explorador, editor, resultados, propiedades y herramientas de administración.
2. **Densidad de información:** permitir que el usuario trabaje con grandes esquemas y resultados sin perder contexto.
3. **Estados de edición:** diferenciar cambios pendientes, guardados, descartados, fallidos y en conflicto.
4. **Acciones destructivas:** mostrar alcance, conexión, base de datos, tabla y número estimado de registros afectados cuando sea posible.
5. **Accesibilidad:** verificar contraste, foco visible, navegación por teclado, etiquetas accesibles y escalado de interfaz.
6. **Errores:** mostrar mensajes accionables sin ocultar el error técnico original.
7. **Consistencia multi-motor:** conservar patrones comunes de interacción y explicar las diferencias específicas del motor.
8. **Operaciones largas:** mostrar progreso, etapa actual, cancelación disponible y resultado verificable.

### Pruebas de usabilidad sugeridas

Solicitar a usuarios que completen tareas reales sin instrucciones:

- Conectar a un servidor y localizar una tabla.
- Encontrar una consulta guardada y ejecutarla.
- Modificar una fila y deshacer el cambio.
- Comparar dos esquemas.
- Migrar una tabla entre motores.
- Diagnosticar una consulta lenta.
- Recuperarse de una conexión fallida.

Registrar tiempo, errores, pasos innecesarios y puntos de confusión. No basar la evaluación exclusivamente en opiniones generales.

---

## 7. CI, releases y distribución

### Aspectos positivos

- Workflow de CI con validación de Rust en varios sistemas operativos.
- Servicios de integración para motores de bases de datos.
- Workflow de releases disparado por tags SemVer.
- Validación de coincidencia entre tag y versión declarada en `package.json`.
- Sincronización de manifiestos Rust a partir de la versión canónica.
- Builds para Windows, macOS universal y Linux.
- Publicación como borrador hasta completar las plataformas.

### Acciones recomendadas

- Hacer obligatoria la firma para releases oficiales (PS-AUD-004).
- Validar que todos los artefactos esperados estén presentes antes de publicar.
- Adjuntar checksums y conservar evidencia de los builds.
- Probar instalación limpia y actualización desde la versión anterior.
- Mantener la versión canónica en un único lugar y comprobar su sincronización.
- Documentar cómo recuperar una publicación fallida sin reutilizar artefactos incompletos.
- Mantener notas de versión orientadas al usuario y no solamente al historial de commits.

---

## 8. Roadmap recomendado

El siguiente plan prioriza reducción de riesgo y calidad demostrable. Las estimaciones son orientativas y deben ajustarse después de dividir el trabajo en tareas pequeñas.

### Fase 1 — Cierre de hallazgos y consistencia documental

**Prioridad:** P1/P2.  
**Objetivo:** eliminar inconsistencias conocidas y cerrar el riesgo de publicación sin firma.

Tareas:

- [x] Corregir el umbral de versión de Oracle para 12.2.
- [x] Actualizar `SECURITY.md` y definir la política real de soporte.
- [x] Actualizar descripciones de Cargo y Tauri.
- [x] Marcar los planes de PostgreSQL y Oracle como históricos o actualizarlos.
- [x] Exigir firma en releases oficiales.
- [x] Revisar las notas de versión y documentación de instalación.

**Criterios de salida:**

- Todos los hallazgos PS-AUD-001 a PS-AUD-004 están resueltos.
- Las pruebas de versión Oracle cubren los casos límite.
- El pipeline rechaza una publicación oficial sin firma.
- Documentación y metadatos describen el producto actual.

### Fase 2 — Contratos y confiabilidad multi-motor

**Prioridad:** P1.  
**Objetivo:** demostrar que las operaciones comunes se comportan correctamente en cada backend.

Tareas:

- [x] Definir una suite de contratos para `DatabaseBackend`.
- [x] Ejecutar los contratos contra MariaDB/MySQL, PostgreSQL, Oracle y SQLite.
- [x] Verificar cancelación, transacciones, streaming y errores no soportados.
- [x] Cubrir operaciones de edición y descarte del grid.
- [x] Añadir casos de regresión para túneles HTTP.
- [x] Documentar las capacidades que son deliberadamente distintas.

**Criterios de salida:**

- Cada backend ejecuta la misma suite contractual o documenta explícitamente las excepciones.
- Ninguna operación no soportada se presenta como completada.
- Los errores de conexión y cancelación tienen resultados verificables.

### Fase 3 — Integridad de datos y migraciones

**Prioridad:** P0/P1.  
**Objetivo:** demostrar equivalencia de los datos migrados y recuperación segura ante fallos.

Tareas:

- [x] Crear datasets de prueba adversariales.
- [x] Añadir pruebas de precisión numérica y enteros grandes.
- [x] Cubrir BLOB/CLOB, nulos, defaults, secuencias e identidades.
- [x] Probar FK compuestas, circulares y dependencias.
- [x] Simular cortes de conexión y reintentos.
- [x] Añadir validación posterior a la transferencia.
- [x] Mostrar discrepancias por tabla y columna.
- [x] Definir claramente qué operaciones son atómicas y cuáles pueden quedar parcialmente aplicadas.

**Criterios de salida:**

- Las pruebas de integridad comparan origen y destino.
- Los fallos parciales se detectan y reportan.
- Los reintentos no duplican datos silenciosamente.
- Los resultados distinguen entre copia completada y copia verificada.

### Fase 4 — E2E de escritorio y accesibilidad

**Prioridad:** P1.  
**Objetivo:** validar la aplicación como producto de escritorio, no solo como conjunto de módulos.

Tareas:

- [ ] Automatizar conexión, consulta, edición y desconexión *(flujos de lógica cubiertos en `desktopFlows.e2e.test.tsx` con jsdom/mocks y flujo inicial en `scripts/e2e/desktop-e2e.mjs` + `run-tauri-driver.sh`; falta ejecutar el recorrido completo sobre el binario Tauri real en CI)*.
- [x] Automatizar descarte y aplicación de cambios en el grid.
- [ ] Automatizar un flujo de transferencia representativo *(cubierto a nivel backend en `transfer_integrity_tests.rs` y lógica frontend en `desktopFlows.e2e.test.tsx`; pendiente sobre binario Tauri real)*.
- [x] Probar estados de error y recuperación.
- [x] Añadir pruebas de teclado y foco.
- [x] Revisar contraste y escalado.
- [ ] Realizar sesiones breves de usabilidad con usuarios externos *(protocolo preparado en `docs/USABILITY_TEST_PROTOCOL.md`; requiere sesiones con usuarios reales)*.

**Criterios de salida:**

- Los flujos críticos tienen pruebas E2E.
- La interfaz permite completar las tareas principales sin depender exclusivamente del ratón.
- Los errores y estados de operación son comprensibles.

### Fase 5 — Rendimiento y observabilidad

**Prioridad:** P2.  
**Objetivo:** sustituir impresiones subjetivas por métricas reproducibles.

Tareas:

- [x] Definir datasets y escenarios de benchmark.
- [x] Medir uso de memoria y latencia del grid.
- [x] Medir streaming y exportación de archivos grandes.
- [x] Medir transferencias directas y por túnel.
- [ ] Registrar resultados por motor y sistema operativo *(línea base Linux x86_64/SQLite/túnel PHP registrada en `docs/BENCHMARKS.md`; escenarios de MySQL/PG/Oracle listos, falta registrar corridas de Windows, macOS y motores de servidor)*.
- [x] Identificar regresiones con umbrales razonables.

**Criterios de salida:**

- Existe una línea base reproducible.
- Las optimizaciones se justifican con mediciones.
- Las regresiones de rendimiento importantes pueden detectarse en CI o en pruebas programadas.

### Fase 6 — Evolución funcional controlada

**Prioridad:** P3.  
**Objetivo:** ampliar el producto sin sacrificar la estabilidad alcanzada.

Tareas posibles, sujetas a evidencia de demanda:

- Mejoras de productividad del editor SQL.
- Mejoras en comparación y sincronización de esquemas.
- Mejoras en diagnóstico y visualización de planes.
- Flujos adicionales de colaboración mediante Workspaces.
- Mejoras de integración PyroStudio/Ragnos.
- Funciones de IA con permisos y confirmaciones explícitas.

**Criterio de salida:**

Cada función nueva debe incluir pruebas, documentación, telemetría local o métricas útiles y una justificación clara de valor para el usuario.

---

## 9. Definition of Done para cambios futuros

Una tarea no debe considerarse terminada únicamente porque compila o porque la interfaz muestra el resultado esperado.

Para cambios que afecten datos, conexiones o motores, exigir:

- [ ] Pruebas unitarias de la lógica nueva.
- [ ] Pruebas de integración en los motores afectados.
- [ ] Pruebas de regresión para los motores no afectados cuando se modifique código compartido.
- [ ] Manejo explícito de errores y cancelación.
- [ ] Validación de permisos y seguridad.
- [ ] Verificación de integridad cuando se escriban o transfieran datos.
- [ ] Actualización de documentación y matriz de capacidades.
- [ ] Revisión de traducciones y accesibilidad si hay cambios de interfaz.
- [ ] Evidencia de CI o indicación explícita de qué pruebas no se pudieron ejecutar.

Para cambios de releases:

- [ ] Versión y tag coinciden.
- [ ] Firma obligatoria en publicaciones oficiales.
- [ ] Artefactos completos para todas las plataformas.
- [ ] Checksums disponibles.
- [ ] Instalación y actualización verificadas.
- [ ] Notas de versión revisadas.

---

## 10. Guía de ejecución para agentes de programación

Este documento puede utilizarse como contexto de trabajo para Antigravity u otros agentes de programación.

Reglas:

1. No intentar resolver todos los hallazgos en un único cambio.
2. Trabajar por fases y tareas pequeñas, con commits enfocados.
3. Inspeccionar el código actual antes de modificarlo; no asumir que la auditoría sigue describiendo cada línea después de cambios posteriores.
4. No reescribir abstracciones multi-motor sin demostrar primero el problema y proponer una migración compatible.
5. No eliminar pruebas existentes para hacer pasar CI.
6. No simular integraciones reales mediante mocks cuando la tarea requiere validar comportamiento del motor.
7. No cambiar versiones, tags ni publicar releases sin autorización explícita del mantenedor.
8. No debilitar Safe Mode, TLS, CSP, bóveda o validaciones de túneles para resolver problemas de conveniencia.
9. Mantener las credenciales fuera de logs, fixtures y artefactos.
10. Al terminar cada tarea, informar archivos modificados, pruebas ejecutadas, resultados y limitaciones.

### Formato recomendado para reportar cada tarea

- **Problema:** qué comportamiento se corrige.
- **Causa raíz:** evidencia concreta en el código.
- **Solución:** cambios realizados y decisiones de diseño.
- **Compatibilidad:** motores y plataformas afectados.
- **Pruebas:** comandos ejecutados y resultados reales.
- **Riesgos residuales:** qué no quedó cubierto.
- **Documentación:** archivos actualizados.

---

## 11. Conclusión

PyroStudio ya tiene suficiente amplitud funcional para competir como herramienta seria de administración de bases de datos. Su arquitectura multi-motor, las herramientas de diagnóstico, el editor, la transferencia de datos, los túneles y la integración con Ragnos le dan una identidad propia.

La siguiente etapa debe centrarse en convertir esa amplitud en confianza: que una edición sea predecible, que una migración pueda verificarse, que una actualización sea auténtica y que cada motor se comporte de forma consistente con sus capacidades reales.

**La recomendación principal es consolidar antes de expandir.** La calidad de PyroStudio no se medirá por cuántas funciones pueda anunciar, sino por cuántas operaciones críticas pueda ejecutar correctamente y demostrar que ejecutó correctamente.

---

## 12. Referencias internas

- [README principal](../README.md)
- [Política de seguridad](../SECURITY.md)
- [Workspaces](WORKSPACES.md)
- [Plan de PostgreSQL](POSTGRESQL_PLAN.md)
- [Plan de Oracle](ORACLE_PLAN.md)
- [Workflow de CI](../.github/workflows/ci.yml)
- [Workflow de releases](../.github/workflows/release.yml)
- [Contribución y firma de releases](../CONTRIBUTING.md)
