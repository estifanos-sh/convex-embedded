import { v } from "convex/values";

import { stateRefused } from "../contract/wire";
import { Secret } from "./sequenced/secret";
import { Contract } from "./contract";
import { Roots } from "./roots";
import { Lineage } from "./sequenced/lineage";
import { query } from "./server";
import type { Priced, Sealed } from "../../../../docs/spec/sync/pages.yaml";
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

/** {@link Sealed}, {@link Refused}, {@link Priced} */
export const page = query({
  get args() {
    return {};
  },
  get returns() {
    return keysValidator();
  },
  handler: async (ctx) => {
    const contract = await Contract.open(ctx.db);
    if ((await contract.stance()) !== "current") throw stateRefused();
    return keys(contract.row);
  },
});

/** {@link Carried}, {@link Priced} */
export const lineages = query({
  get args() {
    return { rows: v.array(v.object({ table: v.string(), id: v.string() })) };
  },
  get returns() {
    return v.array(v.string());
  },
  handler: async (ctx, { rows }) => await new Lineage(ctx.db).of(rows),
});

/** {@link Priced} */
export const named = query({
  get args() {
    const rows = v.array(v.object({ table: v.string(), lineage: v.string() }));
    return { rows, held: v.optional(rows) };
  },
  get returns() {
    return v.array(v.union(v.string(), v.null()));
  },
  handler: async (ctx, { rows, held }) => await new Lineage(ctx.db).hosted(rows, held),
});

/** {@link Rooted}, {@link Priced} */
export const rooted = query({
  get args() {
    return { table: v.string(), row: v.string() };
  },
  get returns() {
    return v.union(v.literal("keyed"), v.literal("keyless"), v.literal("unrooted"));
  },
  handler: async (ctx, { table, row }) => {
    if ((await (await Contract.open(ctx.db)).stance()) !== "current") throw stateRefused();
    return await new Roots(ctx.db).rooted(table, row);
  },
});
