import type { StoreSchema, TableDef } from "../storage/types";
import { Walk } from "../schema/id";

/** A table as the runtime holds it: its definition, and the id walk its document compiles to. */
export type Table = TableDef & { readonly walk: Walk };

export type Schema = Map<string, Table>;

export function tables(schema: StoreSchema): Schema {
  return new Map(schema.tables.map((t) => [t.name, { ...t, walk: Walk.compile(t.document) }]));
}
