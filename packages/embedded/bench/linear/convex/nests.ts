import { makeFunctionReference } from "convex/server";
import { type GenericId, v } from "convex/values";

import { replicated } from "./_embedded/nests";
import type { Join } from "../../../../../docs/spec/mutations/nested.yaml";

/**
 * The `nested` check (`bench/nested.ts`): a replicated mutation whose nested calls each write a
 * row, the deployment's run joining them to its record ({@link Join}), at two scales,
 * and one whose large collaborative writes come before a nested call.
 */

const written = makeFunctionReference<"mutation", { id: GenericId<"nests">; body: string }>(
  "nests:write",
);

/** `count` rows of the run from `from` on, each its body. */
export const seed = replicated.mutation({
  args: { run: v.string(), from: v.number(), count: v.number(), body: v.string() },
  handler: async (ctx, { run, from, count, body }) => {
    for (let n = from; n < from + count; n++) await ctx.db.insert("nests", { run, n, body });
    return null;
  },
});

/** One row's body written: each nested call of `fan` and `large`. */
export const write = replicated.internalMutation({
  args: { id: v.id("nests"), body: v.string() },
  handler: async (ctx, { id, body }) => {
    await ctx.db.patch(id, { body });
  },
});

/**
 * Each of the run's rows written by a nested call of its own, and what the transaction had spent
 * once they returned written to the first row.
 */
export const fan = replicated.mutation({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const rows = await ctx.db
      .query("nests")
      .withIndex("by_run", (q) => q.eq("run", run))
      .collect();
    for (const row of rows) await ctx.runMutation(written, { id: row._id, body: `${row.body}!` });
    const first = rows[0];
    if (first === undefined) return null;
    const metrics = await ctx.meta.getTransactionMetrics();
    const spent = Object.fromEntries(
      Object.entries(metrics).map(([metric, { used }]) => [metric, used]),
    );
    await ctx.db.patch(first._id, { spent });
    return null;
  },
});

/**
 * The run's rows read, the first `writes` of them written whole by the caller, then the first by
 * a nested call; what the transaction had spent then written to the first row.
 */
export const large = replicated.mutation({
  args: { run: v.string(), writes: v.number() },
  handler: async (ctx, { run, writes }) => {
    const rows = await ctx.db
      .query("nests")
      .withIndex("by_run", (q) => q.eq("run", run))
      .collect();
    for (const row of rows.slice(0, writes)) await ctx.db.patch(row._id, { body: `${row.body}!` });
    const first = rows[0];
    if (first === undefined) return null;
    await ctx.runMutation(written, { id: first._id, body: `${first.body}!?` });
    const metrics = await ctx.meta.getTransactionMetrics();
    const spent = Object.fromEntries(
      Object.entries(metrics).map(([metric, { used }]) => [metric, used]),
    );
    await ctx.db.patch(first._id, { spent });
    return null;
  },
});

const born = makeFunctionReference<
  "mutation",
  { run: string; n: number; id: GenericId<"nests">; write: boolean }
>("nests:sibling");

/** Row `n` of the run inserted and row `id`'s body written, when `write`: each call of `siblings`. */
export const sibling = replicated.internalMutation({
  args: { run: v.string(), n: v.number(), id: v.id("nests"), write: v.boolean() },
  handler: async (ctx, { run, n, id, write }) => {
    if (!write) return null;
    await ctx.db.insert("nests", { run, n, body: "born" });
    await ctx.db.patch(id, { body: "a!" });
    return null;
  },
});

/** One nested call for each of the run's rows, all started before any returns. */
export const siblings = replicated.mutation({
  args: { run: v.string(), writes: v.array(v.boolean()) },
  handler: async (ctx, { run, writes }) => {
    const rows = await ctx.db
      .query("nests")
      .withIndex("by_run", (q) => q.eq("run", run))
      .collect();
    await Promise.all(
      rows.map((row, at) =>
        ctx.runMutation(born, {
          run,
          n: rows.length + at,
          id: row._id,
          write: writes[at] === true,
        }),
      ),
    );
    return null;
  },
});

/** The run's rows. */
export const list = replicated.query({
  args: { run: v.string() },
  handler: (ctx, { run }) =>
    ctx.db
      .query("nests")
      .withIndex("by_run", (q) => q.eq("run", run))
      .collect(),
});

/** The run's row `n`. */
export const get = replicated.query({
  args: { run: v.string(), n: v.number() },
  handler: (ctx, { run, n }) =>
    ctx.db
      .query("nests")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", n))
      .unique(),
});
