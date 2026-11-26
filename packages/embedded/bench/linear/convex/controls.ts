import {
  makeFunctionReference,
  mutationGeneric,
  paginationOptsValidator,
  queryGeneric,
  type DataModelFromSchemaDefinition,
  type MutationBuilder,
  type QueryBuilder,
} from "convex/server";
import { v } from "convex/values";

import type schema from "./schema";
import type { Stateless } from "../../../../../docs/spec/sync/pages.yaml";

type Model = DataModelFromSchemaDefinition<typeof schema>;
const mutation: MutationBuilder<Model, "public"> = mutationGeneric;
const query: QueryBuilder<Model, "public"> = queryGeneric;

const pull = makeFunctionReference<"query">("embedded:pull");
const pulled = makeFunctionReference<"query">("pulled:rows");

/** {@link Stateless} */
export const spent = query({
  args: { run: v.string(), count: v.number(), request: v.optional(v.any()) },
  handler: async (ctx, { run, count, request }) => {
    const before = await ctx.meta.getTransactionMetrics();
    const answer: unknown =
      request === undefined
        ? await ctx.runQuery(pulled, { run, paginationOpts: { numItems: count, cursor: null } })
        : await ctx.runQuery(pull, { request });
    const after = await ctx.meta.getTransactionMetrics();
    const held = (value: unknown, key: string): unknown[] => {
      const items: unknown = Object(value)[key];
      return Array.isArray(items) ? items : [];
    };
    const rows =
      request === undefined
        ? held(answer, "page")
        : held(answer, "pages").flatMap((page) => held(page, "changes"));
    return {
      ranges: after.databaseQueries.used - before.databaseQueries.used,
      documents: after.documentsRead.used - before.documentsRead.used,
      rows: rows.length,
      lineages: rows.filter((row) => Object(row).lineage !== undefined).length,
    };
  },
});

export const seed = mutation({
  args: {
    run: v.string(),
    count: v.number(),
    bytes: v.optional(v.number()),
    from: v.optional(v.number()),
  },
  handler: async (ctx, { run, count, bytes = 0, from = 0 }) => {
    const ids = [];
    for (let n = from; n < from + count; n += 1)
      ids.push(await ctx.db.insert("controlRows", { run, n, body: `${n}:`.padEnd(bytes, "x") }));
    return ids;
  },
});

export const kinds = query({
  args: { run: v.string() },
  handler: async (ctx, { run }) =>
    await ctx.db
      .query("kinds")
      .withIndex("by_run", (q) => q.eq("run", run))
      .collect(),
});

export const set = mutation({
  args: { id: v.id("controlRows"), body: v.string() },
  handler: async (ctx, { id, body }) => {
    await ctx.db.patch(id, { body });
    return null;
  },
});

export const bump = mutation({
  args: { run: v.string(), n: v.number(), body: v.string() },
  handler: async (ctx, { run, n, body }) => {
    const row = await ctx.db
      .query("controlRows")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", n))
      .unique();
    if (row !== null) await ctx.db.patch(row._id, { body });
    return null;
  },
});

export const keyed = mutation({
  args: { rows: v.array(v.object({ run: v.string(), n: v.number() })), text: v.string() },
  handler: async (ctx, { rows, text }) => {
    for (const { run, n } of rows) {
      const row = await ctx.db
        .query("controlRows")
        .withIndex("by_run", (q) => q.eq("run", run).eq("n", n))
        .unique();
      if (row !== null) await ctx.db.patch(row._id, { body: row.body + text });
    }
    return null;
  },
});

/** `notes:edit` with `run`, on a plain row: the `found` check's control (`bench/found.ts`). */
export const revise = mutation({
  args: { run: v.string(), pos: v.number(), text: v.string() },
  handler: async (ctx, { run, pos, text }) => {
    const row = await ctx.db
      .query("controlRows")
      .withIndex("by_run", (q) => q.eq("run", run))
      .first();
    if (row === null) throw new Error(`no control row for ${run}`);
    const chars = Array.from(row.body);
    chars.splice(Math.min(pos, chars.length), 0, ...Array.from(text));
    await ctx.db.patch(row._id, { body: chars.join("") });
    return null;
  },
});

export const noop = mutation({
  args: { nonce: v.number() },
  handler: () => null,
});

export const empty = query({
  args: { nonce: v.number() },
  handler: () => null,
});

export const rows = query({
  args: { run: v.string(), paginationOpts: paginationOptsValidator },
  handler: async (ctx, { run, paginationOpts }) =>
    await ctx.db
      .query("controlRows")
      .withIndex("by_run", (q) => q.eq("run", run))
      .paginate(paginationOpts),
});

export const heads = query({
  args: { run: v.string(), paginationOpts: paginationOptsValidator },
  handler: async (ctx, { run, paginationOpts }) => {
    const result = await ctx.db
      .query("controlRows")
      .withIndex("by_run", (q) => q.eq("run", run))
      .paginate(paginationOpts);
    return { ...result, page: result.page.map(({ _id, n }) => ({ _id, n })) };
  },
});

export const point = query({
  args: { run: v.string(), nonce: v.number() },
  handler: async (ctx, { run }) =>
    await ctx.db
      .query("controlRows")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", 0))
      .unique(),
});

export const window = query({
  args: { run: v.string(), lo: v.number(), hi: v.number() },
  handler: async (ctx, { run, lo, hi }) =>
    await ctx.db
      .query("controlRows")
      .withIndex("by_run", (q) => q.eq("run", run).gte("n", lo).lt("n", hi))
      .collect(),
});

export const shapeSeed = mutation({
  args: { run: v.string(), n: v.number(), fields: v.any() },
  handler: async (ctx, { run, n, fields }) => {
    await ctx.db.insert("controlShapes", { run, n, fields });
    return null;
  },
});

export const shapeSet = mutation({
  args: { run: v.string(), n: v.number(), key: v.string(), value: v.any() },
  handler: async (ctx, { run, n, key, value }) => {
    const row = await ctx.db
      .query("controlShapes")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", n))
      .unique();
    if (row !== null) await ctx.db.patch(row._id, { fields: { ...row.fields, [key]: value } });
    return null;
  },
});

export const shapePage = query({
  args: { run: v.string(), paginationOpts: paginationOptsValidator },
  handler: async (ctx, { run, paginationOpts }) =>
    await ctx.db
      .query("controlShapes")
      .withIndex("by_run", (q) => q.eq("run", run))
      .paginate(paginationOpts),
});

/** The `parity` stage's plain control for `ceilings:patch`. */
export const patch = mutation({
  args: { run: v.string(), count: v.number() },
  handler: async (ctx, { run, count }) => {
    const rows = await ctx.db
      .query("controlRows")
      .withIndex("by_run", (q) => q.eq("run", run))
      .take(count);
    for (const row of rows) await ctx.db.patch(row._id, { body: `${row.body}!` });
    return rows.length;
  },
});

/** The `parity` stage's plain control for `ceilings:fill`'s inserts. */
export const fill = mutation({
  args: { run: v.string(), count: v.number() },
  handler: async (ctx, { run, count }) => {
    for (let n = 0; n < count; n += 1) await ctx.db.insert("controlRows", { run, n, body: "" });
    return null;
  },
});

/** The `parity` stage's plain control for `ceilings:all`. */
export const all = query({
  args: { run: v.string() },
  handler: async (ctx, { run }) =>
    (
      await ctx.db
        .query("controlRows")
        .withIndex("by_run", (q) => q.eq("run", run))
        .collect()
    ).length,
});

/** The `parity` stage's plain control for `ceilings:joined`. */
export const joined = query({
  args: { run: v.string(), count: v.number() },
  handler: async (ctx, { run, count }) => {
    const rows = await ctx.db
      .query("controlRows")
      .withIndex("by_run", (q) => q.eq("run", run))
      .take(count);
    let found = 0;
    for (const row of rows) if ((await ctx.db.get(row._id)) !== null) found += 1;
    return found;
  },
});
