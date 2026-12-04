/**
 * Connection "generation" counter. Bumped whenever the live session changes
 * (connect / disconnect / clearSchema) so in-flight schema loads started against a
 * previous server can detect they are stale and discard their results.
 */
let schemaSession = 0;

export function currentSchemaSession(): number {
  return schemaSession;
}

export function bumpSchemaSession(): number {
  schemaSession += 1;
  return schemaSession;
}
