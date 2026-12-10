# Protocolo de pruebas de usabilidad — PyroStudio

Este protocolo acompaña la Fase 4 de `docs/AUDIT_2026.md` para realizar sesiones breves (20–30 minutos) con usuarios externos sin instrucciones previas.

## Tareas evaluadas

1. **Conectar y localizar una tabla:** crear o abrir un perfil de conexión y navegar hasta una tabla específica en el explorador.
2. **Consulta guardada:** localizar una consulta favorita o guardada y ejecutarla.
3. **Edición y descarte en el grid:** modificar una celda, previsualizar el SQL pendiente y deshacer el cambio sin aplicarlo.
4. **Comparación de esquemas:** abrir *Schema Diff* y comparar dos bases/esquemas.
5. **Migración entre motores:** iniciar el asistente de transferencia, seleccionar una tabla y revisar la verificación posterior.
6. **Diagnóstico de consulta lenta:** ejecutar `EXPLAIN` sobre una consulta y leer la recomendación principal.
7. **Recuperación ante error de conexión:** provocar o simular una conexión fallida, interpretar el mensaje y reintentar.

## Métricas a registrar por tarea

| Métrica | Descripción |
|---|---|
| Tiempo total (s) | Desde el inicio hasta completar la tarea |
| Éxito | Completada sin ayuda / con pista / fallida |
| Pasos innecesarios | Clics o menús abiertos por confusión |
| Errores / dudas | Mensajes poco claros o etiquetas ambiguas |
| Accesibilidad | Uso de teclado (`Ctrl+K`, `Tab`, `Esc`), legibilidad y contraste |
