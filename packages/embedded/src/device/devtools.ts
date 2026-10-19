import type { Placement } from "./registry";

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

function replacing(placement: Placement) {
  return {
    kind: "mutation",
    visibility: "internal",
    placement,
    handler: async ({ db }: { db: Db }, { table, id, fields }: Args): Promise<null> => {
      const typed = db.normalizeId(table, id);
      if (typed === null) throw new Error(`replace: id does not belong to table ${table}`);
      await db.replace(typed, fields);
      return null;
    },
  };
}

function removing(placement: Placement) {
  return {
    kind: "mutation",
    visibility: "internal",
    placement,
    handler: async ({ db }: { db: Db }, { table, id }: Args): Promise<null> => {
      const typed = db.normalizeId(table, id);
      if (typed !== null && (await db.get(typed)) !== null) await db.delete(typed);
      return null;
    },
  };
}

/**
 * What the devtools' row editor does to the store, as mutations the core runs like any other:
 * a document replaced by its editor's fields, or erased, in a table both the device and the
 * deployment hold or in one the device alone does.
 */
export const devtools = {
  replace: replacing("replicated"),
  replaceDevice: replacing("local"),
  remove: removing("replicated"),
  removeDevice: removing("local"),
};
