import type { Devtools } from "../../../../docs/spec/errors/unsupported.yaml";

/** The module the runtime's own functions are registered under. */
export const DEVTOOLS = "$devtools";

interface Db {
  normalizeId(table: string, id: string): string | null;
  get(id: string): Promise<unknown>;
  replace(id: string, fields: Record<string, unknown>): Promise<void>;
  delete(id: string): Promise<void>;
}

interface Args {
  table: string;
  id: string;
  fields: Record<string, unknown>;
}

/**
 * What the devtools' row editor does to the store, as local mutations the core runs like any
 * other: a device table's document replaced by its editor's fields, or erased. A replicated row's
 * edit is the core's refusal of a local function's write to it ({@link Devtools}).
 */
export const devtools = {
  replace: {
    kind: "mutation",
    visibility: "internal",
    placement: "local",
    handler: async ({ db }: { db: Db }, { table, id, fields }: Args): Promise<null> => {
      const typed = db.normalizeId(table, id);
      if (typed === null) throw new Error(`replace: id does not belong to table ${table}`);
      await db.replace(typed, fields);
      return null;
    },
  },
  remove: {
    kind: "mutation",
    visibility: "internal",
    placement: "local",
    handler: async ({ db }: { db: Db }, { table, id }: Args): Promise<null> => {
      const typed = db.normalizeId(table, id);
      if (typed !== null && (await db.get(typed)) !== null) await db.delete(typed);
      return null;
    },
  },
};
