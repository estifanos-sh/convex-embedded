import type { GenericSchema, SchemaDefinition } from "convex/server";

import { EmbeddedSchema } from "../../src/schema/define";

/** A plain Convex schema read as an embedded one: every table replicated. */
export function embedded(schema: SchemaDefinition<GenericSchema, boolean>): EmbeddedSchema {
  return (
    EmbeddedSchema.decode(schema) ?? new EmbeddedSchema(schema.tables, undefined, "replicated")
  );
}
