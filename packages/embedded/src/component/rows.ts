import { type GenericValidator, type Infer, v } from "convex/values";

import { stateRefused } from "../contract/wire";
import { Secret } from "./sequenced/secret";
import { Contract } from "./contract";
import { Roots, rootedValidator } from "./roots";
import { Lineage, lineagedValidator } from "./sequenced/lineage";
import { query, type QueryCtx } from "./server";
import type { Priced, Sealed, Unreturned } from "../../../../docs/spec/sync/pages.yaml";
import type { Rooted } from "../../../../docs/spec/fields/sealed.yaml";
import type { Carried } from "../../../../docs/spec/fields/lineage.yaml";
import type { Hosted, Refused } from "../../../../docs/spec/sync/reset.md";

export const experimental_reuseContext = true;

const keysValidator = () => v.object({ caps: v.bytes() });

/** {@link Sealed} */
const keys = (row: Contract["row"]): { caps: ArrayBuffer } => {
  const caps = Secret.decode(row)?.caps;
  if (caps === undefined) throw Contract.unsealed();
  return { caps: caps.slice().buffer };
};

/** {@link Sealed}, {@link Hosted} */
export const span = query({
  get args() {
    return {};
  },
  get returns() {
    return keysValidator();
  },
  handler: async (ctx) => keys((await Contract.open(ctx.db)).row),
});

/** {@link Sealed}, {@link Refused}, {@link Priced}, {@link Unreturned} */
export const page = query({
  get args() {
    return { slot: v.optional(v.string()) };
  },
  get returns() {
    return v.object({
      ...keysValidator().fields,
      ask: v.optional(v.object({ identity: v.string(), digest: v.string() })),
    });
  },
  handler: async (ctx, { slot }) => {
    const contract = await Contract.open(ctx.db);
    if ((await contract.stance()) !== "current") throw stateRefused();
    const held =
      slot === undefined
        ? null
        : await ctx.db
            .query("asks")
            .withIndex("by_slot", (q) => q.eq("slot", slot))
            .unique();
    return {
      ...keys(contract.row),
      ...(held === null ? {} : { ask: { identity: held.identity, digest: held.digest } }),
    };
  },
});

/** {@link Priced} */
const listed = <Row extends GenericValidator, Answer extends GenericValidator>(
  row: () => Row,
  answer: () => Answer,
  answered: (db: QueryCtx["db"], rows: Infer<Row>[]) => Promise<Infer<Answer>[]>,
) =>
  query({
    get args() {
      return { rows: v.array(row()) };
    },
    get returns() {
      return v.array(answer());
    },
    handler: async (ctx, { rows }) => await answered(ctx.db, rows),
  });

/** {@link Carried}, {@link Priced} */
export const lineages = listed(
  () => v.object({ table: v.string(), id: v.string() }),
  () => v.string(),
  async (db, rows) => await new Lineage(db).of(rows),
);

/** {@link Priced} */
export const named = listed(
  lineagedValidator,
  () => v.union(v.string(), v.null()),
  async (db, rows) => await new Lineage(db).hosted(rows),
);

/** {@link Rooted}, {@link Priced} */
export const rooted = listed(
  () => v.object({ table: v.string(), row: v.string() }),
  rootedValidator,
  async (db, rows) => await new Roots(db).of(rows),
);
