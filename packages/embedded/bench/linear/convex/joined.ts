import { makeFunctionReference } from "convex/server";
import { ConvexError, type GenericId, v } from "convex/values";

import { type MutationCtx, type QueryCtx, replicated, revisions } from "./_embedded/joined";
import type { Snapshot } from "../../../../../docs/spec/fields/log.yaml";
import type { Serial } from "../../../../../docs/spec/mutations/nested.yaml";
import type { Made, Replicas } from "../../../../../docs/spec/mutations/revisions.yaml";

/** The `joined` check (`bench/joined.ts`), over the `nested` check's rows. */

const history = revisions("nests");
const pairings = revisions("pairs");

const written = makeFunctionReference<"mutation", { id: GenericId<"nests">; body: string }>(
  "nests:write",
);

/** {@link Snapshot}: a named row read by `get` before the run writes its text. */
export const got = replicated.mutation({
  args: { id: v.id("nests") },
  handler: async (ctx, { id }) => {
    const row = await ctx.db.get(id);
    if (row !== null) await ctx.db.patch(id, { body: `${row.body}!` });
    return null;
  },
});

/** `got`'s write with no read before it. */
export const unread = replicated.mutation({
  args: { id: v.id("nests"), body: v.string() },
  handler: async (ctx, { id, body }) => {
    await ctx.db.patch(id, { body });
    return null;
  },
});

/** {@link Serial}: a revision checkpoint taken while a nested call writing its row is pending. */
export const revised = replicated.mutation({
  args: { id: v.id("nests") },
  handler: async (ctx, { id }) => {
    const pending = ctx.runMutation(written, { id, body: "revised" });
    await history.create(ctx, id);
    await pending;
    return null;
  },
});

/** A revision of the row with `spent` written to `value`: its `revId`. */
export const saved = replicated.mutation({
  args: { id: v.id("nests"), value: v.any() },
  handler: async (ctx, { id, value }) => {
    await ctx.db.patch(id, { spent: value });
    return (await history.create(ctx, id)).revId;
  },
});

/** `spent` written to `value`, then the revision `revId` restored over it, which retains it. */
export const swapped = replicated.mutation({
  args: { id: v.id("nests"), value: v.any(), revId: v.string() },
  handler: async (ctx, { id, value, revId }) => {
    await ctx.db.patch(id, { spent: value });
    await history.restore(ctx, id, revId);
    return null;
  },
});

/** `spent` written to `value`, refused where the row's run is flagged, which only the deployment holds. */
export const denied = replicated.mutation({
  args: { id: v.id("nests"), value: v.any() },
  handler: async (ctx, { id, value }) => {
    const row = await ctx.db.get(id);
    if (row === null) throw new ConvexError({ refused: "missing" });
    await ctx.db.patch(id, { spent: value });
    const flagged = await ctx.db
      .query("flags")
      .withIndex("by_run", (q) => q.eq("run", row.run))
      .first();
    if (flagged !== null) throw new ConvexError({ refused: "flagged" });
    return null;
  },
});

/** A nested call writing the row, then the revision `revId` restored over it. */
export const rejoined = replicated.mutation({
  args: { id: v.id("nests"), revId: v.string() },
  handler: async (ctx, { id, revId }) => {
    await ctx.runMutation(written, { id, body: "rejoined" });
    await history.restore(ctx, id, revId);
    return null;
  },
});

/** {@link Made}: two rows inserted, then a revision of each, in reverse where the run is flagged. */
export const reversed = replicated.mutation({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const first = await ctx.db.insert("nests", { run, n: 100, body: "first" });
    const second = await ctx.db.insert("nests", { run, n: 101, body: "second" });
    const flagged = await ctx.db
      .query("flags")
      .withIndex("by_run", (q) => q.eq("run", run))
      .first();
    for (const id of flagged === null ? [first, second] : [second, first])
      await history.create(ctx, id);
    return null;
  },
});

/**
 * Each of `run`'s rows from `from` on with its revisions, returned whole, so a replica holding this
 * keeps them offline ({@link Replicas}).
 */
export const listed = replicated.query({
  args: { run: v.string(), from: v.number() },
  handler: async (ctx, { run, from }) => {
    const rows = await ctx.db
      .query("nests")
      .withIndex("by_run", (q) => q.eq("run", run).gte("n", from))
      .collect();
    const listed = [];
    for (const { _id, n } of rows)
      listed.push({
        n,
        revisions: (await history.list(ctx, _id, { numItems: 10, cursor: null })).page,
      });
    return listed;
  },
});

/** How many revisions the replica holds of each of `run`'s rows from `from` on. */
export const counted = replicated.query({
  args: { run: v.string(), from: v.number() },
  handler: async (ctx, { run, from }) => {
    const rows = await ctx.db
      .query("nests")
      .withIndex("by_run", (q) => q.eq("run", run).gte("n", from))
      .collect();
    const counts = [];
    for (const { _id } of rows)
      counts.push((await history.list(ctx, _id, { numItems: 10, cursor: null })).page.length);
    return counts;
  },
});

/** The row's revisions as the replica holds them: each one's value as its JSON's length. */
export const held = replicated.query({
  args: { id: v.id("nests") },
  handler: async (ctx, { id }) => {
    const { page } = await history.list(ctx, id, { numItems: 10, cursor: null });
    return page.map(({ revId, origin, status, value }) => ({
      revId,
      origin,
      status,
      bytes: JSON.stringify(value).length,
    }));
  },
});

/** `id` in a string of `other`'s, and both ids sorted and joined in another. */
export const keyed = replicated.mutation({
  args: { id: v.id("nests"), other: v.id("nests") },
  handler: async (ctx, { id, other }) => {
    const pair = [id, other].sort().join(":");
    await ctx.db.patch(other, { spent: { one: `dm:${id}`, pair } });
    return null;
  },
});

const both = { one: v.id("nests"), two: v.id("nests") };
type Both = { one: GenericId<"nests">; two: GenericId<"nests"> };

/** The row pairing two others, whichever way round it was written. */
const pairOf = async (ctx: Pick<QueryCtx, "db">, { one, two }: Both) => {
  const read = (first: GenericId<"nests">, second: GenericId<"nests">) =>
    ctx.db
      .query("pairs")
      .withIndex("by_pair", (q) => q.eq("one", first).eq("two", second))
      .first();
  return (await read(one, two)) ?? (await read(two, one));
};

export const paired = replicated.mutation({
  args: both,
  handler: async (ctx, args) => {
    if ((await pairOf(ctx, args)) === null) await ctx.db.insert("pairs", args);
    return null;
  },
});

/** The `late` check's rows naming two others: by the ids it is given, or by those of a row it reads. */
export const named = replicated.mutation({
  args: { ...both, kind: v.string() },
  handler: (ctx, args) => ctx.db.insert("pairs", args),
});

export const copied = replicated.mutation({
  args: { from: v.id("pairs"), kind: v.string() },
  handler: async (ctx, { from, kind }) => {
    const pair = await ctx.db.get(from);
    if (pair !== null) await ctx.db.insert("pairs", { one: pair.one, two: pair.two, kind });
    return null;
  },
});

/** The `swung` check's write: `one` moved to the row's `two`, then back, leaving the row as it was. */
export const swung = replicated.mutation({
  args: { id: v.id("pairs") },
  handler: async (ctx, { id }) => {
    const row = await ctx.db.get(id);
    if (row === null) return null;
    await ctx.db.patch(id, { one: row.two });
    await ctx.db.patch(id, { one: row.one });
    return null;
  },
});

export const kinds = replicated.query({
  args: {},
  handler: (ctx) => ctx.db.query("pairs").take(100),
});

export const naming = replicated.query({
  args: { one: v.id("nests") },
  handler: (ctx, { one }) =>
    ctx.db
      .query("pairs")
      .withIndex("by_pair", (q) => q.eq("one", one))
      .take(100),
});

export const pairing = replicated.query({ args: both, handler: pairOf });

export const pairs = replicated.query({
  args: {},
  handler: (ctx) => ctx.db.query("pairs").take(100),
});

/** Both rows, and what `holder`'s record counts under `other`'s `_id`, as a handler looks a row up in
 * a map. */
export const tallied = replicated.query({
  args: { holder: v.id("nests"), other: v.id("nests") },
  handler: async (ctx, { holder, other }) => {
    const [held, named] = [await ctx.db.get(holder), await ctx.db.get(other)];
    if (held === null || named === null) return null;
    const count: unknown = held.spent?.[named._id];
    return { held, named, count: typeof count === "number" ? count : 0 };
  },
});

/** The `saved` check's savepoint of a row that names two others: its `revId`. */
export const recorded = replicated.mutation({
  args: { id: v.id("pairs") },
  handler: async (ctx, { id }) => (await pairings.create(ctx, id)).revId,
});

/** That savepoint removed. */
export const discarded = replicated.mutation({
  args: { id: v.id("pairs"), revId: v.string() },
  handler: (ctx, { id, revId }) => pairings.remove(ctx, id, revId),
});

/** The row beside its savepoint as each read of a revision answers it. */
export const records = replicated.query({
  args: { id: v.id("pairs"), revId: v.string() },
  handler: async (ctx, { id, revId }) => {
    const row = await ctx.db.get(id);
    if (row === null) return null;
    const [newest] = await pairings.newest(ctx, [id]);
    return {
      row,
      get: await pairings.get(ctx, id, revId),
      list: (await pairings.list(ctx, id, { numItems: 1, cursor: null })).page[0] ?? null,
      newest: newest ?? null,
      scoped: await pairings.scoped(ctx, row.one),
    };
  },
});

/** The savepoint restored over the row: the row then, and the revision `restore` answered. */
export const reinstated = replicated.mutation({
  args: { id: v.id("pairs"), revId: v.string() },
  handler: async (ctx, { id, revId }) => {
    const restore = await pairings.restore(ctx, id, revId);
    return { row: await ctx.db.get(id), restore };
  },
});

const unflagged = async (ctx: MutationCtx, kind: string): Promise<void> => {
  const flagged = await ctx.db
    .query("flags")
    .withIndex("by_run", (q) => q.eq("run", kind))
    .first();
  if (flagged !== null) throw new ConvexError({ refused: "flagged" });
};

/** `kind` written to the row, refused where that kind is flagged, which only the deployment holds. */
export const kinded = replicated.mutation({
  args: { id: v.id("pairs"), kind: v.string() },
  handler: async (ctx, { id, kind }) => {
    await ctx.db.patch(id, { kind });
    await unflagged(ctx, kind);
    return null;
  },
});

/** A pair of `kind`, refused where that kind is flagged, which only the deployment holds. */
export const barred = replicated.mutation({
  args: { ...both, kind: v.string() },
  handler: async (ctx, args) => {
    const id = await ctx.db.insert("pairs", args);
    await unflagged(ctx, args.kind);
    return id;
  },
});

/** The pairs in the order of the index on their ids. */
export const ranked = replicated.query({
  args: {},
  handler: (ctx) => ctx.db.query("pairs").withIndex("by_pair").take(100),
});

/** The rows whose `run` sorts below `id`'s row's `_id`, or past it, in the order of the index on that
 * string. */
export const beside = replicated.query({
  args: { id: v.id("nests"), below: v.boolean() },
  handler: async (ctx, { id, below }) => {
    const row = await ctx.db.get(id);
    if (row === null) return null;
    return await ctx.db
      .query("nests")
      .withIndex("by_run", (q) => (below ? q.lt("run", row._id) : q.gt("run", row._id)))
      .take(100);
  },
});

export const balloted = replicated.mutation({
  args: { n: v.number() },
  handler: async (ctx, { n }) => {
    await ctx.db.insert("ballots", { n, title: "a" });
    return null;
  },
});

export const experimental_reuseContext = true;
