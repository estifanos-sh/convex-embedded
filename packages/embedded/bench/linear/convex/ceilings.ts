import { makeFunctionReference, type QueryMeta } from "convex/server";
import { ConvexError, type GenericId, v } from "convex/values";

import { replicated, revisions } from "./_embedded/ceilings";
import { LIMITS } from "../../../src/lib/limits";

// The `ceiling` check (`bench/ceiling.ts`): a replicated mutation whose inserts bring its record's
// replay to a Convex limit.

/**
 * `rows` rows of the run, each a body of `bytes` characters but the last, of `last`. A `dry` run
 * throws once every insert is in, so it writes nothing and says only that the run fit.
 */
export const fill = replicated.mutation({
  args: {
    run: v.string(),
    rows: v.number(),
    bytes: v.number(),
    last: v.number(),
    dry: v.boolean(),
  },
  handler: async (ctx, { run, rows, bytes, last, dry }) => {
    for (let n = 0; n < rows; n++)
      await ctx.db.insert("ceilings", { run, n, body: "a".repeat(n === rows - 1 ? last : bytes) });
    if (dry) throw new ConvexError("fits");
    return null;
  },
});

const history = revisions("nests");

const written = makeFunctionReference<"mutation", { id: GenericId<"nests">; body: string }>(
  "ceilings:write",
);

export const write = replicated.internalMutation({
  args: { id: v.id("nests"), body: v.string() },
  handler: async (ctx, { id, body }) => {
    await ctx.db.patch(id, { body });
  },
});

const spending = async (ctx: { meta: QueryMeta }) => {
  const { used, remaining } = (await ctx.meta.getTransactionMetrics()).databaseQueries;
  return { queries: used, predicted: LIMITS.indexRanges - used - remaining };
};

/**
 * The run's first `calls` texts each written by a nested call, then checkpointed when `checkpoints`;
 * a `dry` run throws what it read and spent, writing nothing, and any other answers it.
 */
export const saves = replicated.mutation({
  args: { run: v.string(), calls: v.number(), checkpoints: v.boolean(), dry: v.boolean() },
  handler: async (ctx, { run, calls, checkpoints, dry }) => {
    const rows = await ctx.db
      .query("nests")
      .withIndex("by_run", (q) => q.eq("run", run))
      .take(calls);
    for (const row of rows) await ctx.runMutation(written, { id: row._id, body: `${row.body}!` });
    if (checkpoints) for (const row of rows) await history.create(ctx, row._id);
    const spent = await spending(ctx);
    if (dry) throw new ConvexError(`fits ${rows.length} ${JSON.stringify(spent)}`);
    const first = rows[0];
    if (first !== undefined) await ctx.db.patch(first._id, { spent });
    return spent;
  },
});

/**
 * The run's first row retained, written by a nested call, then `reads` reads of keys no row
 * holds, and retained again: the record's last call is the component's, after its join holds the
 * checkpoint it takes. A `dry` run throws what it spent, writing nothing.
 */
export const ends = replicated.mutation({
  args: { run: v.string(), reads: v.number(), dry: v.boolean() },
  handler: async (ctx, { run, reads, dry }) => {
    const row = await ctx.db
      .query("nests")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", 0))
      .unique();
    if (row === null) throw new ConvexError("the run holds no first row");
    await history.create(ctx, row._id);
    await ctx.runMutation(written, { id: row._id, body: `${row.body}!` });
    for (let n = 0; n < reads; n++)
      await ctx.db
        .query("ceilings")
        .withIndex("by_run", (q) => q.eq("run", run).eq("n", n))
        .first();
    await history.create(ctx, row._id);
    const spent = await spending(ctx);
    if (dry) throw new ConvexError(`fits ${reads} ${JSON.stringify(spent)}`);
    await ctx.db.patch(row._id, { spent });
    return spent;
  },
});

const wrote = makeFunctionReference<
  "mutation",
  { id: GenericId<"nests">; body: string; fields: number }
>("ceilings:texts");

export const texts = replicated.internalMutation({
  args: { id: v.id("nests"), body: v.string(), fields: v.number() },
  handler: async (ctx, { id, body, fields }) => {
    await ctx.db.patch(
      id,
      fields === 1 ? { body } : { body, second: `${body}2`, third: `${body}3` },
    );
  },
});

/** The run's first `calls` rows, each a nested call writing `fields` of their texts, 1 or 3. */
export const trio = replicated.mutation({
  args: { run: v.string(), calls: v.number(), fields: v.number() },
  handler: async (ctx, { run, calls, fields }) => {
    const rows = await ctx.db
      .query("nests")
      .withIndex("by_run", (q) => q.eq("run", run))
      .take(calls);
    for (const row of rows)
      await ctx.runMutation(wrote, { id: row._id, body: `${row.body}!`, fields });
    const spent = await spending(ctx);
    const first = rows[0];
    if (first !== undefined) await ctx.db.patch(first._id, { spent });
    return spent;
  },
});
