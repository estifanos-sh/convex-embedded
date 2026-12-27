import { makeFunctionReference, paginationOptsValidator } from "convex/server";
import { ConvexError, type GenericId, v } from "convex/values";

import { replicated, revisions } from "./_embedded/titles";

const edited = makeFunctionReference<
  "mutation",
  { id: GenericId<"titles">; pos: number; remove: number; text: string }
>("titles:edit");

const history = revisions("titles");

/** The most rows one search answers in the `search` check. */
const RESULTS = 25;

/** Title `n` of `run`, a row of its own, so each row's creation time is its own; with `named`, its
 * text the id of a title of `named` inserted before it. */
export const seed = replicated.mutation({
  args: { run: v.string(), n: v.number(), title: v.string(), named: v.optional(v.string()) },
  handler: async (ctx, { run, n, title, named }) => {
    const text =
      named === undefined ? title : await ctx.db.insert("titles", { run: named, n, title });
    await ctx.db.insert("titles", { run, n, title: text });
    return null;
  },
});

/** Every title of every run: a device holding them all ranks over what the deployment's index holds. */
export const list = replicated.query({
  args: {},
  handler: async (ctx) => await ctx.db.query("titles").collect(),
});

/** The titles of `run` in `n` order, a page at a time: a note's blocks, each a collaborative text. */
export const paged = replicated.query({
  args: { run: v.string(), paginationOpts: paginationOptsValidator },
  handler: async (ctx, { run, paginationOpts }) =>
    await ctx.db
      .query("titles")
      .withIndex("by_run", (q) => q.eq("run", run))
      .paginate(paginationOpts),
});

/** Each of `ids` by its `n` alone, and `shown` whole: a run reading many rows, none of whose titles it returns. */
export const refs = replicated.query({
  args: { ids: v.array(v.id("titles")), shown: v.id("titles") },
  handler: async (ctx, { ids, shown }) => ({
    ns: await Promise.all(ids.map(async (id) => (await ctx.db.get(id))?.n ?? null)),
    shown: await ctx.db.get(shown),
  }),
});

/** The titles of `run` with an `n` of 0 or more, newest first: the rows `stagedSearch` stages (`n` -1) are filtered out. */
export const kept = replicated.query({
  args: { run: v.string(), paginationOpts: paginationOptsValidator },
  handler: async (ctx, { run, paginationOpts }) =>
    await ctx.db
      .query("titles")
      .withIndex("by_run", (q) => q.eq("run", run))
      .order("desc")
      .filter((q) => q.gte(q.field("n"), 0))
      .paginate(paginationOpts),
});

/** The titles of `run` a page at a time, those carrying a body filtered out after `paginate`. */
export const shown = replicated.query({
  args: { run: v.string(), paginationOpts: paginationOptsValidator },
  handler: async (ctx, { run, paginationOpts }) => {
    const read = await ctx.db
      .query("titles")
      .withIndex("by_run", (q) => q.eq("run", run))
      .paginate(paginationOpts);
    return { ...read, page: read.page.filter(({ body }) => body === undefined) };
  },
});

export const tagged = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const rows = await ctx.db
      .query("titles")
      .withIndex("by_run", (q) => q.eq("run", run))
      .collect();
    return rows.filter(({ tags }) => tags?.includes("public"));
  },
});

export const titled = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const row = await ctx.db
      .query("titles")
      .withIndex("by_run", (q) => q.eq("run", run))
      .first();
    return row?.title ?? null;
  },
});

export const stubs = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const rows = await ctx.db
      .query("titles")
      .withIndex("by_run", (q) => q.eq("run", run))
      .collect();
    return rows.map(({ _id, n }) => ({ _id, n, locked: true }));
  },
});

export const stripped = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const rows = await ctx.db
      .query("titles")
      .withIndex("by_run", (q) => q.eq("run", run))
      .collect();
    for (const row of rows) delete row.body;
    return rows;
  },
});

export const open = replicated.query({
  args: { run: v.string(), count: v.number() },
  handler: async (ctx, { run, count }) => {
    const rows = await ctx.db
      .query("titles")
      .withIndex("by_run", (q) => q.eq("run", run))
      .take(count);
    return rows.filter(({ body }) => body === undefined);
  },
});

/**
 * `runs` runs under `run`, each three titles carrying the body `n` and, in a run of its own, a
 * control row carrying `m`, and one more control carrying `shut`: each run's first title and its
 * control, by id.
 */
export const stand = replicated.mutation({
  args: { run: v.string(), from: v.number(), runs: v.number() },
  handler: async (ctx, { run, from, runs }) => {
    if (from === 0)
      await ctx.db.insert("titles", { run: `${run}:shut:ctl`, n: 0, title: "ctl", body: "shut" });
    const stood = [];
    for (let at = from; at < from + runs; at += 1) {
      const control = await ctx.db.insert("titles", {
        run: `${run}:${at}:ctl`,
        n: 0,
        title: "ctl",
        body: "m",
      });
      const rows = [];
      for (let n = 0; n < 3; n += 1)
        rows.push(
          await ctx.db.insert("titles", { run: `${run}:${at}`, n, title: `t${n}`, body: "n" }),
        );
      stood.push({ row: rows[0], control });
    }
    return stood;
  },
});

/** The first title of `run` whole, beside the body alone of the run's control row, which it returns none of. */
export const labeled = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const control = await ctx.db
      .query("titles")
      .withIndex("by_run", (q) => q.eq("run", `${run}:ctl`))
      .first();
    const row = await ctx.db
      .query("titles")
      .withIndex("by_run", (q) => q.eq("run", run))
      .first();
    return { row, label: control?.body ?? null };
  },
});

/** The titles of `run` whose body is no less than its control row's: a list a row it never returns decides. */
export const above = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const control = await ctx.db
      .query("titles")
      .withIndex("by_run", (q) => q.eq("run", `${run}:ctl`))
      .first();
    const rows = await ctx.db
      .query("titles")
      .withIndex("by_run", (q) => q.eq("run", run))
      .collect();
    return rows.filter(({ body }) => (body ?? "") >= (control?.body ?? ""));
  },
});

/** The titles of `run` beside their count and the body of the control row: a value derived from the rows returned. */
export const counted = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const control = await ctx.db
      .query("titles")
      .withIndex("by_run", (q) => q.eq("run", `${run}:ctl`))
      .first();
    const rows = await ctx.db
      .query("titles")
      .withIndex("by_run", (q) => q.eq("run", run))
      .collect();
    return { count: rows.length, rows, label: control?.body ?? null };
  },
});

/** Title `id` whole while the control row of the run it is in carries `m`, as a check of a row's resource admits it. */
export const admitted = replicated.query({
  args: { id: v.id("titles") },
  handler: async (ctx, { id }) => {
    const row = await ctx.db.get(id);
    if (row === null) return null;
    const control = await ctx.db
      .query("titles")
      .withIndex("by_run", (q) => q.eq("run", `${row.run}:ctl`))
      .first();
    return control?.body === "m" ? row : null;
  },
});

/** Title `id` whole, beside the body alone of the row `control` names by its id. */
export const named = replicated.query({
  args: { id: v.id("titles"), control: v.id("titles") },
  handler: async (ctx, { id, control }) => {
    const named = await ctx.db.get(control);
    return { row: await ctx.db.get(id), label: named?.body ?? null };
  },
});

/**
 * A title `n` 100 of `run` carrying its control row's body, refused where the run has no control
 * row: a write behind a check of a row its caller may not hold.
 */
export const guarded = replicated.mutation({
  args: { run: v.string(), title: v.string() },
  handler: async (ctx, { run, title }) => {
    const control = await ctx.db
      .query("titles")
      .withIndex("by_run", (q) => q.eq("run", `${run}:ctl`))
      .first();
    if (control === null) throw new ConvexError("no control");
    return await ctx.db.insert("titles", { run, n: 100, title, body: control.body });
  },
});

/** Title `id`'s body set to that of the row `control` names by its id, refused where no row holds it. */
export const noted = replicated.mutation({
  args: { id: v.id("titles"), control: v.id("titles") },
  handler: async (ctx, { id, control }) => {
    const named = await ctx.db.get(control);
    if (named === null) throw new ConvexError("no control");
    await ctx.db.patch(id, { body: `noted ${named.body ?? ""}` });
    return null;
  },
});

/** `move`, its handler catching what the patch throws: the write stands only if the patch did. */
export const caught = replicated.mutation({
  args: { id: v.id("titles"), run: v.string() },
  handler: async (ctx, { id, run }) => {
    await ctx.db.patch(id, { run }).catch(() => undefined);
    return null;
  },
});

/** A function that answers itself, so each link of a chain of its calls is a call site. */
type Again = () => Again;
const again: Again = () => again;

/** The length of `held` through 512 call sites no other run makes, so the first run to make them
 * reads this body and unpacks its sites, 10 KiB, more than two of QuickJS's 4 KiB arenas, beside
 * the buffer it holds: a refusal there whatever the pack. */
function sited(held: Uint8Array): number {
  again()()()()()()()()()()()()()()()()()()()()()()()()()()()()()()()();
  again()()()()()()()()()()()()()()()()()()()()()()()()()()()()()()()();
  again()()()()()()()()()()()()()()()()()()()()()()()()()()()()()()()();
  again()()()()()()()()()()()()()()()()()()()()()()()()()()()()()()()();
  again()()()()()()()()()()()()()()()()()()()()()()()()()()()()()()()();
  again()()()()()()()()()()()()()()()()()()()()()()()()()()()()()()()();
  again()()()()()()()()()()()()()()()()()()()()()()()()()()()()()()()();
  again()()()()()()()()()()()()()()()()()()()()()()()()()()()()()()()();
  again()()()()()()()()()()()()()()()()()()()()()()()()()()()()()()()();
  again()()()()()()()()()()()()()()()()()()()()()()()()()()()()()()()();
  again()()()()()()()()()()()()()()()()()()()()()()()()()()()()()()()();
  again()()()()()()()()()()()()()()()()()()()()()()()()()()()()()()()();
  again()()()()()()()()()()()()()()()()()()()()()()()()()()()()()()()();
  again()()()()()()()()()()()()()()()()()()()()()()()()()()()()()()()();
  again()()()()()()()()()()()()()()()()()()()()()()()()()()()()()()()();
  again()()()()()()()()()()()()()()()()()()()()()()()()()()()()()()()();
  return held.length;
}

/** Title `n` of `run` inserted, then `mib` strings of 1 MiB held at once, or with `caught` one
 * buffer of `mib` MiB whose refusal it catches before asking for a buffer of 1 GiB, or with `bytes`
 * one buffer of that many bytes, then with `linked` a body no run has read ({@link sited}) and a
 * nested call into a module (`nests`) no run has loaded: past Convex's function memory limit the
 * run ends and its insert never lands. */
export const exhaust = replicated.mutation({
  args: {
    run: v.string(),
    n: v.number(),
    mib: v.number(),
    caught: v.optional(v.boolean()),
    bytes: v.optional(v.number()),
    linked: v.optional(v.boolean()),
  },
  handler: async (ctx, { run, n, mib, caught, bytes, linked }) => {
    await ctx.db.insert("titles", { run, n, title: "exhausted" });
    if (bytes !== undefined) {
      const buffer = new Uint8Array(bytes);
      if (linked !== true) return buffer.length;
      const length = sited(buffer);
      await ctx.runMutation(makeFunctionReference<"mutation">("nests:seed"), {
        run,
        from: 0,
        count: 0,
        body: "",
      });
      return length;
    }
    if (caught === true) {
      try {
        new Uint8Array(mib << 20);
      } catch {
        return new Uint8Array(1 << 30).length;
      }
      return 0;
    }
    const held: string[] = [];
    for (let at = 0; at < mib; at++) held.push(`${at}`.padEnd(1 << 20, "x"));
    return held.length;
  },
});

/** `remove` scalars at `pos` of title `id` replaced by `text`. */
export const edit = replicated.mutation({
  args: { id: v.id("titles"), pos: v.number(), remove: v.number(), text: v.string() },
  handler: async (ctx, { id, pos, remove, text }) => {
    const row = await ctx.db.get(id);
    if (row === null) throw new Error(`title ${id} not found`);
    const chars = Array.from(row.title);
    chars.splice(Math.min(pos, chars.length), remove, ...Array.from(text));
    await ctx.db.patch(id, { title: chars.join("") });
    return null;
  },
});

/** The titles of `run` that `query` matches, best first, each by its `n`: `limit` of them. */
export const search = replicated.query({
  args: { run: v.string(), query: v.string(), limit: v.optional(v.number()) },
  handler: async (ctx, { run, query, limit }) =>
    (
      await ctx.db
        .query("titles")
        .withSearchIndex("search_title", (q) => q.search("title", query).eq("run", run))
        .take(limit ?? RESULTS)
    ).map(({ n, title }) => ({ n, title })),
});

/** `search` run by a mutation: its search reads what the mutation's transaction reads. */
export const found = replicated.mutation({
  args: { run: v.string(), query: v.string(), limit: v.optional(v.number()) },
  handler: async (ctx, { run, query, limit }) =>
    (
      await ctx.db
        .query("titles")
        .withSearchIndex("search_title", (q) => q.search("title", query).eq("run", run))
        .take(limit ?? RESULTS)
    ).map(({ n, title }) => ({ n, title })),
});

/** The ids of the titles of `run`, by `n`: the first `count`, or all. */
export const ids = replicated.query({
  args: { run: v.string(), count: v.optional(v.number()) },
  handler: async (ctx, { run, count }) => {
    const titles = ctx.db.query("titles").withIndex("by_run", (q) => q.eq("run", run));
    const rows = count === undefined ? await titles.collect() : await titles.take(count);
    return rows.map(({ _id, title }) => ({ id: _id, title }));
  },
});

/** The titles of `run` with `lo <= n < hi`. */
export const window = replicated.query({
  args: { run: v.string(), lo: v.number(), hi: v.number() },
  handler: async (ctx, { run, lo, hi }) =>
    await ctx.db
      .query("titles")
      .withIndex("by_run", (q) => q.eq("run", run).gte("n", lo).lt("n", hi))
      .collect(),
});

/** Every title of `run` with `lo <= n < hi` and `n` a multiple of `every` retitled `title`. */
export const mark = replicated.mutation({
  args: { run: v.string(), lo: v.number(), hi: v.number(), every: v.number(), title: v.string() },
  handler: async (ctx, { run, lo, hi, every, title }) => {
    const rows = await ctx.db
      .query("titles")
      .withIndex("by_run", (q) => q.eq("run", run).gte("n", lo).lt("n", hi))
      .collect();
    for (const row of rows) if (row.n % every === 0) await ctx.db.patch(row._id, { title });
    return null;
  },
});

/** `n` titles of `run` reading `title`, in one mutation. */
export const seedMany = replicated.mutation({
  args: { run: v.string(), n: v.number(), title: v.string(), from: v.optional(v.number()) },
  handler: async (ctx, { run, n, title, from }) => {
    for (let at = from ?? 0; at < (from ?? 0) + n; at += 1)
      await ctx.db.insert("titles", { run, n: at, title });
    return null;
  },
});

/**
 * Stages `staged` rows of `run` each carrying a `size`-byte body and no title, then, with `search`,
 * counts the titles of `run` that `query` matches, a row at a time: a stream of as many chunks as
 * it has rows' doublings, each ranked over the staged rows.
 */
export const stagedSearch = replicated.mutation({
  args: {
    run: v.string(),
    query: v.string(),
    staged: v.number(),
    size: v.number(),
    search: v.boolean(),
  },
  handler: async (ctx, { run, query, staged, size, search }) => {
    const body = "x".repeat(size);
    for (let at = 0; at < staged; at += 1) {
      await ctx.db.insert("titles", { run, n: -1, title: "", body });
    }
    if (!search) return null;
    let count = 0;
    const found = ctx.db
      .query("titles")
      .withSearchIndex("search_title", (q) => q.search("title", query).eq("run", run));
    for await (const _ of found) count += 1;
    return count;
  },
});

/** Title `id` moved to `run`, a filter its search index reads (`bench/search.ts`'s writer). */
export const move = replicated.mutation({
  args: { id: v.id("titles"), run: v.string() },
  handler: async (ctx, { id, run }) => {
    await ctx.db.patch(id, { run });
    return null;
  },
});

/**
 * `text` typed into title `id` at `pos` by two nested calls of one transaction, half each: two
 * writes of one searched field at one commit timestamp.
 */
export const twice = replicated.mutation({
  args: { id: v.id("titles"), pos: v.number(), text: v.string() },
  handler: async (ctx, { id, pos, text }) => {
    const chars = Array.from(text);
    const half = Math.floor(chars.length / 2);
    await ctx.runMutation(edited, { id, pos, remove: 0, text: chars.slice(0, half).join("") });
    await ctx.runMutation(edited, {
      id,
      pos: pos + half,
      remove: 0,
      text: chars.slice(half).join(""),
    });
    return null;
  },
});

/** Title `id` moved to `run`, its text written again unchanged in the same patch. */
export const retitle = replicated.mutation({
  args: { id: v.id("titles"), run: v.string() },
  handler: async (ctx, { id, run }) => {
    const row = await ctx.db.get(id);
    if (row === null) throw new Error(`title ${id} not found`);
    await ctx.db.patch(id, { run, title: row.title });
    return null;
  },
});

/** Title `id`'s body, a plain column no index reads. */
export const annotate = replicated.mutation({
  args: { id: v.id("titles"), body: v.string(), tags: v.optional(v.array(v.string())) },
  handler: async (ctx, { id, body, tags }) => {
    await ctx.db.patch(id, tags === undefined ? { body } : { body, tags });
    return null;
  },
});

/**
 * `text` typed into title `id` at `pos`, then the title deleted, in one transaction: a placement's
 * version and the row's delete at one commit timestamp (`bench/searchhosted.ts`).
 */
export const cut = replicated.mutation({
  args: { id: v.id("titles"), pos: v.number(), text: v.string() },
  handler: async (ctx, { id, pos, text }) => {
    const row = await ctx.db.get(id);
    if (row === null) throw new Error(`title ${id} not found`);
    const chars = Array.from(row.title);
    chars.splice(Math.min(pos, chars.length), 0, ...Array.from(text));
    await ctx.db.patch(id, { title: chars.join("") });
    await ctx.db.delete(id);
    return null;
  },
});

/** Title `id` deleted. */
export const remove = replicated.mutation({
  args: { id: v.id("titles") },
  handler: async (ctx, { id }) => {
    await ctx.db.delete(id);
    return null;
  },
});

/** Deletes `take` of the titles of `run`: whether none is left. */
export const clear = replicated.mutation({
  args: { run: v.string(), take: v.number() },
  handler: async (ctx, { run, take }) => {
    const titles = await ctx.db
      .query("titles")
      .withIndex("by_run", (q) => q.eq("run", run))
      .take(take);
    for (const title of titles) await ctx.db.delete(title._id);
    return titles.length < take;
  },
});

/**
 * Each `rejected` revision of title `id`: the after-image's title its device archived, and the
 * code and `ConvexError` data the deployment refused it with.
 */
export const archive = replicated.query({
  args: { id: v.id("titles") },
  handler: async (ctx, { id }) => {
    const titles: { title: string; code: string | undefined; data: unknown }[] = [];
    for (let cursor: string | null = null, done = false; !done;) {
      const listed = await history.list(ctx, id, { numItems: 256, cursor });
      for (const revision of listed.page)
        if (revision.origin === "rejected")
          titles.push({
            title: revision.value?.title ?? "",
            code: revision.code,
            data: revision.data ?? null,
          });
      cursor = listed.continueCursor;
      done = listed.isDone;
    }
    return titles;
  },
});

/**
 * The first title of `run` and the `n` of its second (`bench/disclosed.ts`): the first returned
 * whole, its title unread, or as its `n` and title read; the second read but never returned.
 */
export const pair = replicated.query({
  args: { run: v.string(), read: v.boolean() },
  handler: async (ctx, { run, read }) => {
    const [first, second] = await ctx.db
      .query("titles")
      .withIndex("by_run", (q) => q.eq("run", run))
      .take(2);
    if (first === undefined || second === undefined) return null;
    return read
      ? { n: first.n, title: first.title, other: second.n }
      : { row: first, other: second.n };
  },
});

/** Title `id`'s text, `null` once no such title stands. */
export const one = replicated.query({
  args: { id: v.id("titles") },
  handler: async (ctx, { id }) => (await ctx.db.get(id))?.title ?? null,
});

export const experimental_reuseContext = true;
