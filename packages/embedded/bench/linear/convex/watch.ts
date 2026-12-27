import { getAuthUserId } from "@convex-dev/auth/server";
import { paginationOptsValidator } from "convex/server";
import { ConvexError, v } from "convex/values";

import { replicated, revisions } from "./_embedded/watch";

const history = revisions("watch");

/** `count` rows of `run` from `from` (0 unless named), each body `bytes` long. */
export const seed = replicated.mutation({
  args: { run: v.string(), count: v.number(), bytes: v.number(), from: v.optional(v.number()) },
  handler: async (ctx, { run, count, bytes, from = 0 }) => {
    for (let n = from; n < from + count; n += 1)
      await ctx.db.insert("watch", { run, n, body: `${n}:`.padEnd(bytes, "x") });
    return null;
  },
});

/** Rewrites row `n` of `run`'s body. */
export const bump = replicated.mutation({
  args: { run: v.string(), n: v.number(), body: v.string() },
  handler: async (ctx, { run, n, body }) => {
    const row = await ctx.db
      .query("watch")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", n))
      .unique();
    if (row !== null) await ctx.db.patch(row._id, { body });
    return null;
  },
});

/** A savepoint of row `n` of `run`; answers its `revId`. */
export const save = replicated.mutation({
  args: { run: v.string(), n: v.number() },
  handler: async (ctx, { run, n }) => {
    const row = await ctx.db
      .query("watch")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", n))
      .unique();
    if (row === null) throw new ConvexError({ code: "EMBEDDED_INVALID_ARGUMENT" });
    return (await history.create(ctx, row._id)).revId;
  },
});

/** Each revision of row `n` of `run` as its `revId` and status alone, holding none whole. */
export const saves = replicated.query({
  args: { run: v.string(), n: v.number() },
  handler: async (ctx, { run, n }) => {
    const row = await ctx.db
      .query("watch")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", n))
      .unique();
    if (row === null) return [];
    const listed = await history.list(ctx, row._id, { numItems: 16, cursor: null });
    return listed.page.map(({ revId, status }) => ({ revId, status }));
  },
});

/** Deletes row `n` of `run`. */
export const drop = replicated.mutation({
  args: { run: v.string(), n: v.number() },
  handler: async (ctx, { run, n }) => {
    const row = await ctx.db
      .query("watch")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", n))
      .unique();
    if (row !== null) await ctx.db.delete(row._id);
    return null;
  },
});

/** Row `n` of `run`'s body alone, which returns none of the row whole. */
export const body = replicated.query({
  args: { run: v.string(), n: v.number() },
  handler: async (ctx, { run, n }) => {
    const row = await ctx.db
      .query("watch")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", n))
      .unique();
    return row?.body ?? null;
  },
});

/** Row `n` of `run` whole, beside the control row `${run}:ctl`'s body alone. */
export const labeled = replicated.query({
  args: { run: v.string(), n: v.number() },
  handler: async (ctx, { run, n }) => {
    const control = await ctx.db
      .query("watch")
      .withIndex("by_run", (q) => q.eq("run", `${run}:ctl`).eq("n", 0))
      .unique();
    const row = await ctx.db
      .query("watch")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", n))
      .unique();
    return { row, label: control?.body ?? null };
  },
});

/** Row `n` of `run` whole, beside the caller `getAuthUserId` answers. */
export const signed = replicated.query({
  args: { run: v.string(), n: v.number() },
  handler: async (ctx, { run, n }) => {
    const user = await getAuthUserId(ctx);
    const row = await ctx.db
      .query("watch")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", n))
      .unique();
    return { row, user };
  },
});

/**
 * The `unreturned` gate's access check (`bench/unreturned.ts`): up to 3 rows of `group`, past the
 * membership row `member-group` its run reads and returns nothing of
 * (docs/spec/sync/pages.yaml, Unreturned).
 */
export const guarded = replicated.query({
  args: { group: v.string() },
  handler: async (ctx, { group }) => {
    if ((await getAuthUserId(ctx)) === null) throw new ConvexError({ code: "NOT_SIGNED_IN" });
    const membership = await ctx.db
      .query("watch")
      .withIndex("by_run", (q) => q.eq("run", `member-${group}`))
      .unique();
    if (membership === null) throw new ConvexError({ code: "FORBIDDEN" });
    return await ctx.db
      .query("watch")
      .withIndex("by_run", (q) => q.eq("run", group))
      .take(3);
  },
});

/** The membership row {@link guarded} reads, returned, so the device that asks holds it. */
export const mine = replicated.query({
  args: { group: v.string() },
  handler: async (ctx, { group }) =>
    await ctx.db
      .query("watch")
      .withIndex("by_run", (q) => q.eq("run", `member-${group}`))
      .take(1),
});

/** Rewrites row `id`'s body, read by its id. */
export const set = replicated.mutation({
  args: { id: v.id("watch"), body: v.string() },
  handler: async (ctx, { id, body }) => {
    if ((await ctx.db.get(id)) !== null) await ctx.db.patch(id, { body });
    return null;
  },
});

/** The rows of `run` with `lo <= n < hi`. */
export const window = replicated.query({
  args: { run: v.string(), lo: v.number(), hi: v.number() },
  handler: async (ctx, { run, lo, hi }) =>
    await ctx.db
      .query("watch")
      .withIndex("by_run", (q) => q.eq("run", run).gte("n", lo).lt("n", hi))
      .collect(),
});

/**
 * How many of `count` rows of `run` exist, each read as a point: the first at the `n` the control
 * row `${run}:ctl` leads its body with, so rewriting that row moves one point of the read.
 */
export const points = replicated.query({
  args: { run: v.string(), count: v.number() },
  handler: async (ctx, { run, count }) => {
    const control = await ctx.db
      .query("watch")
      .withIndex("by_run", (q) => q.eq("run", `${run}:ctl`).eq("n", 0))
      .unique();
    const first = control === null ? 0 : Number(control.body.split(":")[0]);
    let found = 0;
    for (let at = 0; at < count; at += 1) {
      const row = await ctx.db
        .query("watch")
        .withIndex("by_run", (q) => q.eq("run", run).eq("n", at === 0 ? first : at))
        .unique();
      if (row !== null) found += 1;
    }
    return found;
  },
});

/**
 * The same `count` points of `run`, led by one more at `n = 0.5` while the control row's body
 * leads with 1: rewriting that row inserts a point among the others.
 */
export const inserted = replicated.query({
  args: { run: v.string(), count: v.number() },
  handler: async (ctx, { run, count }) => {
    const control = await ctx.db
      .query("watch")
      .withIndex("by_run", (q) => q.eq("run", `${run}:ctl`).eq("n", 0))
      .unique();
    const extra = control !== null && Number(control.body.split(":")[0]) === 1;
    let found = 0;
    for (let at = extra ? -1 : 0; at < count; at += 1) {
      const row = await ctx.db
        .query("watch")
        .withIndex("by_run", (q) => q.eq("run", run).eq("n", at < 0 ? 0.5 : at))
        .unique();
      if (row !== null) found += 1;
    }
    return found;
  },
});

/**
 * `window`, refused while the control row `${run}:ctl` leads its body with `refuse`: rewriting
 * that row refuses the page and answers it again.
 */
export const gated = replicated.query({
  args: { run: v.string(), lo: v.number(), hi: v.number() },
  handler: async (ctx, { run, lo, hi }) => {
    const control = await ctx.db
      .query("watch")
      .withIndex("by_run", (q) => q.eq("run", `${run}:ctl`).eq("n", 0))
      .unique();
    if (control?.body.startsWith("refuse") === true) throw new ConvexError("gated");
    return await ctx.db
      .query("watch")
      .withIndex("by_run", (q) => q.eq("run", run).gte("n", lo).lt("n", hi))
      .collect();
  },
});

/** The rows of `run` in `n` order, a page at a time. */
export const paged = replicated.query({
  args: { run: v.string(), paginationOpts: paginationOptsValidator },
  handler: async (ctx, { run, paginationOpts }) =>
    await ctx.db
      .query("watch")
      .withIndex("by_run", (q) => q.eq("run", run))
      .paginate(paginationOpts),
});

/** `paged`, its call naming the options of a second page beside its own, which it never reads. */
export const beside = replicated.query({
  args: {
    run: v.string(),
    paginationOpts: paginationOptsValidator,
    beside: paginationOptsValidator,
  },
  handler: async (ctx, { run, paginationOpts }) =>
    await ctx.db
      .query("watch")
      .withIndex("by_run", (q) => q.eq("run", run))
      .paginate(paginationOpts),
});

/**
 * `run`'s `pad` rows a page at a time, every row sharing the index's one value (`seeked.ts`); a
 * distinct `view` is a list of its own, which no copy of another view's pages answers.
 */
export const padded = replicated.query({
  args: { run: v.string(), view: v.string(), paginationOpts: paginationOptsValidator },
  handler: async (ctx, { run, paginationOpts }) =>
    await ctx.db
      .query("pad")
      .withIndex("by_run", (q) => q.eq("run", run))
      .paginate(paginationOpts),
});

/** Deletes `run`'s `pad` row `n`. */
export const unpad = replicated.mutation({
  args: { run: v.string(), n: v.number() },
  handler: async (ctx, { run, n }) => {
    for await (const row of ctx.db.query("pad").withIndex("by_run", (q) => q.eq("run", run)))
      if (row.n === n) await ctx.db.delete(row._id);
    return null;
  },
});

/** `paged` but the rows whose body is `hidden`, which its read takes and filters out. */
export const shown = replicated.query({
  args: { run: v.string(), paginationOpts: paginationOptsValidator },
  handler: async (ctx, { run, paginationOpts }) =>
    await ctx.db
      .query("watch")
      .withIndex("by_run", (q) => q.eq("run", run))
      .filter((q) => q.neq(q.field("body"), "hidden"))
      .paginate(paginationOpts),
});

/** The rows of `run` by `_id` and `n` alone, a page at a time: a list that reads no `body`. */
export const heads = replicated.query({
  args: { run: v.string(), paginationOpts: paginationOptsValidator },
  handler: async (ctx, { run, paginationOpts }) => {
    const result = await ctx.db
      .query("watch")
      .withIndex("by_run", (q) => q.eq("run", run))
      .paginate(paginationOpts);
    return { ...result, page: result.page.map(({ _id, n }) => ({ _id, n })) };
  },
});

/** `paged`, each row whose body is `hidden` by its `_id` and `n` alone. */
export const brief = replicated.query({
  args: { run: v.string(), paginationOpts: paginationOptsValidator },
  handler: async (ctx, { run, paginationOpts }) => {
    const result = await ctx.db
      .query("watch")
      .withIndex("by_run", (q) => q.eq("run", run))
      .paginate(paginationOpts);
    return {
      ...result,
      page: result.page.map((row) => (row.body === "hidden" ? { _id: row._id, n: row.n } : row)),
    };
  },
});

/** `paged`, beside whether the run's mark row `${run}:mark` exists, which it reads and never returns. */
export const marked = replicated.query({
  args: { run: v.string(), paginationOpts: paginationOptsValidator },
  handler: async (ctx, { run, paginationOpts }) => {
    const mark = await ctx.db
      .query("watch")
      .withIndex("by_run", (q) => q.eq("run", `${run}:mark`).eq("n", 0))
      .unique();
    const result = await ctx.db
      .query("watch")
      .withIndex("by_run", (q) => q.eq("run", run))
      .paginate(paginationOpts);
    return { ...result, marked: mark !== null };
  },
});

/** `paged`, each row wrapped in an object of its own, as a list that shapes its items returns. */
export const wrapped = replicated.query({
  args: { run: v.string(), paginationOpts: paginationOptsValidator },
  handler: async (ctx, { run, paginationOpts }) => {
    const result = await ctx.db
      .query("watch")
      .withIndex("by_run", (q) => q.eq("run", run))
      .paginate(paginationOpts);
    return { ...result, page: result.page.map((row) => ({ row, n: row.n })) };
  },
});

/** Moves row `n` of `run` to `n = to` under the run `into`. */
export const move = replicated.mutation({
  args: { run: v.string(), n: v.number(), into: v.string(), to: v.number() },
  handler: async (ctx, { run, n, into, to }) => {
    const row = await ctx.db
      .query("watch")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", n))
      .unique();
    if (row !== null) await ctx.db.patch(row._id, { run: into, n: to });
    return null;
  },
});

/** `shown`, each page's rows in reverse. */
export const reversed = replicated.query({
  args: { run: v.string(), paginationOpts: paginationOptsValidator },
  handler: async (ctx, { run, paginationOpts }) => {
    const result = await ctx.db
      .query("watch")
      .withIndex("by_run", (q) => q.eq("run", run))
      .filter((q) => q.neq(q.field("body"), "hidden"))
      .paginate(paginationOpts);
    return { ...result, page: result.page.toReversed() };
  },
});

/** `shown`, each row wrapped in an object of its own. */
export const boxed = replicated.query({
  args: { run: v.string(), paginationOpts: paginationOptsValidator },
  handler: async (ctx, { run, paginationOpts }) => {
    const result = await ctx.db
      .query("watch")
      .withIndex("by_run", (q) => q.eq("run", run))
      .filter((q) => q.neq(q.field("body"), "hidden"))
      .paginate(paginationOpts);
    return { ...result, page: result.page.map((row) => ({ row, n: row.n })) };
  },
});

/** `shown`, each row joined to the run's author row, the common join an enriched list returns. */
export const mixed = replicated.query({
  args: { run: v.string(), paginationOpts: paginationOptsValidator },
  handler: async (ctx, { run, paginationOpts }) => {
    const author = await ctx.db
      .query("watch")
      .withIndex("by_run", (q) => q.eq("run", `${run}:author`))
      .first();
    const result = await ctx.db
      .query("watch")
      .withIndex("by_run", (q) => q.eq("run", run))
      .filter((q) => q.neq(q.field("body"), "hidden"))
      .paginate(paginationOpts);
    return { ...result, page: result.page.map((row) => ({ ...row, author })) };
  },
});

/**
 * The rows of `run`, each beside its place, its `body` spread over the row's, the run's author row
 * beside its role and the row's `_id` and `n` beside its place again: joins whose rows nest in rows.
 */
export const joined = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const rows = await ctx.db
      .query("watch")
      .withIndex("by_run", (q) => q.eq("run", run))
      .collect();
    const author = await ctx.db
      .query("watch")
      .withIndex("by_run", (q) => q.eq("run", `${run}:author`))
      .first();
    return rows.map((row, at) => ({
      ...row,
      at,
      body: `${row.body}:joined`,
      author: author === null ? null : { ...author, role: "author" },
      brief: { _id: row._id, n: row.n, at },
    }));
  },
});

/** The row `id`, or null while no row holds it. */
export const get = replicated.query({
  args: { id: v.id("watch") },
  handler: async (ctx, { id }) => await ctx.db.get(id),
});

/** The ids one range of `by_id` around `at` holds, in the order it reads them. */
export const idRange = replicated.query({
  args: { at: v.id("watch"), range: v.string() },
  handler: async (ctx, { at, range }) => {
    const rows = ctx.db.query("watch");
    const read = async (query: { collect(): Promise<{ _id: string }[]> }): Promise<string[]> =>
      (await query.collect()).map((row) => row._id);
    switch (range) {
      case "all":
        return await read(rows.withIndex("by_id"));
      case "allDesc":
        return await read(rows.withIndex("by_id").order("desc"));
      case "gt":
        return await read(rows.withIndex("by_id", (q) => q.gt("_id", at)));
      case "gte":
        return await read(rows.withIndex("by_id", (q) => q.gte("_id", at)));
      case "lt":
        return await read(rows.withIndex("by_id", (q) => q.lt("_id", at)));
      case "lte":
        return await read(rows.withIndex("by_id", (q) => q.lte("_id", at)));
      case "eq":
        return await read(rows.withIndex("by_id", (q) => q.eq("_id", at)));
      case "gtDesc":
        return await read(rows.withIndex("by_id", (q) => q.gt("_id", at)).order("desc"));
      default:
        return await read(rows.withIndex("by_id", (q) => q.lt("_id", at)).order("desc"));
    }
  },
});

/** A page of the rows past `at` in `by_id`, each by its id, ascending or descending. */
export const idPaged = replicated.query({
  args: { at: v.id("watch"), descending: v.boolean(), paginationOpts: paginationOptsValidator },
  handler: async (ctx, { at, descending, paginationOpts }) => {
    const page = await ctx.db
      .query("watch")
      .withIndex("by_id", (q) => (descending ? q.lt("_id", at) : q.gt("_id", at)))
      .order(descending ? "desc" : "asc")
      .paginate(paginationOpts);
    return { ...page, page: page.page.map((row) => row._id) };
  },
});

/** The `pageStatus` a mutation's own `paginate` of `run` answers, as its handler branches on it. */
export const scanned = replicated.mutation({
  args: { run: v.string(), paginationOpts: paginationOptsValidator },
  handler: async (ctx, { run, paginationOpts }) => {
    const { pageStatus } = await ctx.db
      .query("watch")
      .withIndex("by_run", (q) => q.eq("run", run))
      .paginate(paginationOpts);
    return pageStatus ?? null;
  },
});

/** `paged`'s page naming a `pageStatus` of its own, beside the one its `paginate` answered. */
export const statused = replicated.query({
  args: { run: v.string(), paginationOpts: paginationOptsValidator },
  handler: async (ctx, { run, paginationOpts }) => {
    const result = await ctx.db
      .query("watch")
      .withIndex("by_run", (q) => q.eq("run", run))
      .paginate(paginationOpts);
    return { ...result, pageStatus: "statused", scanned: result.pageStatus ?? null };
  },
});

/** `paged`'s page marked `SplitRequired` once a row of it is `flagged`, else none; with `omit`,
 * its `pageStatus` and `splitCursor` left out, as Convex lets a handler return. */
export const flagged = replicated.query({
  args: {
    run: v.string(),
    paginationOpts: paginationOptsValidator,
    omit: v.optional(v.boolean()),
  },
  handler: async (ctx, { run, paginationOpts, omit }) => {
    const result = await ctx.db
      .query("watch")
      .withIndex("by_run", (q) => q.eq("run", run))
      .paginate(paginationOpts);
    if (omit === true)
      return { page: result.page, isDone: result.isDone, continueCursor: result.continueCursor };
    const flagged = result.page.some((row) => row.body === "flagged");
    return { ...result, pageStatus: flagged ? ("SplitRequired" as const) : null };
  },
});

export const experimental_reuseContext = true;
