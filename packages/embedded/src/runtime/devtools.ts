import type { Devtools } from "../../../../docs/spec/errors/unsupported.yaml";
import type { Own } from "../../../../docs/spec/runtime/shim.yaml";

/** {@link Own} */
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

/** {@link Own} {@link Devtools} */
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
