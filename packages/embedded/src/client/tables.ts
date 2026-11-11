import type { StoreSchema, TableDef } from "../storage/types";
import { Walk } from "../schema/id";
import type { Kind } from "../sequence/schema";
import { Kinds } from "../server/kinds";

/** A table as the runtime holds it: its definition, and the id walk its document compiles to. */
export type Table = TableDef & { readonly walk: Walk };

export type Schema = Map<string, Table>;

export function tables(schema: StoreSchema): Schema {
  return new Map(
    schema.tables.map((t) => {
      const fields = (t.mergeFields ?? []).map((field): [string, Kind] => [
        field.field,
        Kinds.of(field),
      ]);
      return [t.name, { ...t, walk: Walk.compile(t.document, { kind: "map", fields }) }];
    }),
  );
}
