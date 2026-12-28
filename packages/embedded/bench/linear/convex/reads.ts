import { componentsGeneric, type FunctionReference, makeFunctionReference } from "convex/server";
import { ConvexError, v } from "convex/values";

import { type QueryCtx, replicated, revisions } from "./_embedded/reads";

const history = revisions("children");
const retired: FunctionReference<"mutation", "internal"> =
  componentsGeneric().embedded.replicas.retire;

/** Row `n` of `run` holding `body`. */
export const insert = replicated.mutation({
  args: { run: v.string(), n: v.number(), body: v.string() },
  handler: async (ctx, { run, n, body }) => await ctx.db.insert("reads", { run, n, body }),
});

/** Rows `from` to `from + count` of `run`, each holding `x`. */
export const bulk = replicated.mutation({
  args: { run: v.string(), from: v.number(), count: v.number() },
  handler: async (ctx, { run, from, count }) => {
    for (let n = from; n < from + count; n += 1)
      await ctx.db.insert("reads", { run, n, body: "x" });
    return null;
  },
});

/** Rewrites row `n` of `run`'s body. */
export const bump = replicated.mutation({
  args: { run: v.string(), n: v.number(), body: v.string() },
  handler: async (ctx, { run, n, body }) => {
    const row = await ctx.db
      .query("reads")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", n))
      .unique();
    if (row !== null) await ctx.db.patch(row._id, { body });
    return null;
  },
});

/** Turns row 0 of `run` `off` and rewrites row `gone`, so the deployment refuses the write once
 * another client deleted `gone`. */
export const flip = replicated.mutation({
  args: { run: v.string(), gone: v.id("reads") },
  handler: async (ctx, { run, gone }) => {
    const flag = await ctx.db
      .query("reads")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", 0))
      .unique();
    if (flag !== null) await ctx.db.patch(flag._id, { body: "off" });
    await ctx.db.patch(gone, { body: "x" });
    return null;
  },
});

/** Rewrites row `id`'s body; refused on the deployment once another client deleted the row. */
export const edit = replicated.mutation({
  args: { id: v.id("reads"), body: v.string() },
  handler: async (ctx, { id, body }) => {
    await ctx.db.patch(id, { body });
    return null;
  },
});

/** Writes row `id`'s body, or `gone` where `ctx.db.get` finds no row, as row `n` of `run`. */
export const seen = replicated.mutation({
  args: { id: v.id("reads"), run: v.string(), n: v.number() },
  handler: async (ctx, { id, run, n }) => {
    const row = await ctx.db.get(id);
    await ctx.db.insert("reads", { run, n, body: row?.body ?? "gone" });
    return null;
  },
});

/** Replaces row `id` with row `n` of `run` holding `body`, unread. */
export const swap = replicated.mutation({
  args: { id: v.id("reads"), run: v.string(), n: v.number(), body: v.string() },
  handler: async (ctx, { id, ...row }) => {
    await ctx.db.replace(id, row);
    return null;
  },
});

/** Deletes row `id`, unread. */
export const drop = replicated.mutation({
  args: { id: v.id("reads") },
  handler: async (ctx, { id }) => {
    await ctx.db.delete(id);
    return null;
  },
});

/** Rewrites row `id`'s body where the row stands, and nothing where it does not. */
export const mend = replicated.mutation({
  args: { id: v.id("reads"), body: v.string() },
  handler: async (ctx, { id, body }) => {
    if ((await ctx.db.get(id)) !== null) await ctx.db.patch(id, { body });
    return null;
  },
});

/** Deletes row `n` of `run`. */
export const remove = replicated.mutation({
  args: { run: v.string(), n: v.number() },
  handler: async (ctx, { run, n }) => {
    const row = await ctx.db
      .query("reads")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", n))
      .unique();
    if (row !== null) await ctx.db.delete(row._id);
    return null;
  },
});

/**
 * Row `n` of `run` holding `body` unless the run holds one already: then no row, or with
 * `refuse` a refusal.
 */
export const claim = replicated.mutation({
  args: { run: v.string(), n: v.number(), body: v.string(), refuse: v.boolean() },
  handler: async (ctx, { run, n, body, refuse }) => {
    const held = await ctx.db
      .query("reads")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", n))
      .first();
    if (held === null) return await ctx.db.insert("reads", { run, n, body });
    if (refuse) throw new ConvexError("taken");
    return null;
  },
});

/** Rows `from` to `from + count` of `run` holding `body`, each unless the run holds one already. */
export const claims = replicated.mutation({
  args: { run: v.string(), from: v.number(), count: v.number(), body: v.string() },
  handler: async (ctx, { run, from, count, body }) => {
    for (let n = from; n < from + count; n += 1) {
      const held = await ctx.db
        .query("reads")
        .withIndex("by_run", (q) => q.eq("run", run).eq("n", n))
        .first();
      if (held === null) await ctx.db.insert("reads", { run, n, body });
    }
    return null;
  },
});

/** What `ctx.db[name]` answers `args`: the data model types no table its schema leaves out. */
const untyped = async (db: object, name: string, args: unknown[]): Promise<unknown> => {
  const call: unknown = Reflect.get(db, name);
  if (typeof call !== "function") throw new ConvexError(`no ${name}`);
  return await Reflect.apply(call, db, args);
};

/** Writes two rows to `strays`, a table no schema names, patches and replaces one and deletes the
 * other, each by its id alone, and answers the one left, or `refused` whatever refused it, which a
 * device's run must not commit as its answer. */
export const stray = replicated.mutation({
  args: { run: v.string(), body: v.string() },
  handler: async (ctx, { run, body }) => {
    try {
      const id = await untyped(ctx.db, "insert", ["strays", { run, body: "" }]);
      await untyped(ctx.db, "patch", [id, { patched: true }]);
      await untyped(ctx.db, "replace", [id, { run, body }]);
      const other = await untyped(ctx.db, "insert", ["strays", { run, body: "deleted" }]);
      await untyped(ctx.db, "delete", [other]);
      const row = await untyped(ctx.db, "get", [id]);
      return typeof row === "object" && row !== null ? Reflect.get(row, "body") : null;
    } catch {
      return "refused";
    }
  },
});

/** Row `n` of `run`, its body whether `id` is one of `strays`, which only the deployment tells;
 * refused with `data` when named. */
export const strayed = replicated.mutation({
  args: { run: v.string(), n: v.number(), id: v.string(), data: v.optional(v.any()) },
  handler: async (ctx, { run, n, id, data }) => {
    const named = await untyped(ctx.db, "normalizeId", ["strays", id]);
    if (data !== undefined) throw new ConvexError(data);
    return await ctx.db.insert("reads", { run, n, body: named === null ? "foreign" : "named" });
  },
});

/** Row `n` of `run`, its body `replica`, the device it removes: an app's sign-out of a device, which
 * only the deployment runs. */
export const retire = replicated.mutation({
  args: { run: v.string(), n: v.number(), replica: v.string() },
  handler: async (ctx, { run, n, replica }) => {
    await ctx.runMutation(retired, { replica });
    return await ctx.db.insert("reads", { run, n, body: replica });
  },
});

/** The reaches of `finds`, a device-only table, that its refusals are caught from. */
const REACHES = ["normalizeId", "get", "query", "insert"];

const reached = async (db: object, name: string, id: string): Promise<null> => {
  const args = name === "query" ? [] : [name === "insert" ? { title: "" } : id];
  const answer = await untyped(db, name, ["finds", ...args]);
  if (name === "query" && typeof answer === "object" && answer !== null)
    await untyped(answer, "first", []);
  return null;
};

/** One reach of `finds`, by its name, whose refusal its caller catches. */
export const reach = replicated.mutation({
  args: { name: v.string(), id: v.string() },
  handler: async (ctx, { name, id }) => await reached(ctx.db, name, id),
});

const reaching = makeFunctionReference<"mutation", { name: string; id: string }, null>(
  "reads:reach",
);

/** Row `n` of `run`, its body what the refusal of each reach of `finds` was to the handler that
 * caught it, reached there and by a nested call, and that body. */
export const caught = replicated.mutation({
  args: { run: v.string(), n: v.number(), id: v.string() },
  handler: async (ctx, { run, n, id }) => {
    const told = (error: unknown) =>
      error instanceof ConvexError
        ? { said: String(error), data: error.data }
        : { plain: String(error) };
    const caught: unknown[] = [];
    for (const name of REACHES) {
      caught.push(await reached(ctx.db, name, id).catch(told));
      caught.push(await ctx.runMutation(reaching, { name, id }).catch(told));
    }
    const body = JSON.stringify(caught);
    await ctx.db.insert("reads", { run, n, body });
    return body;
  },
});

/** What each call Convex refuses with a plain `Error` was to the handler that caught it. */
export const misused = replicated.mutation({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const row = { run, n: -1, body: "" };
    const gone = await ctx.db.insert("reads", row);
    await ctx.db.delete(gone);
    const misuses: readonly (readonly [string, unknown[]])[] = [
      ["get", [""]],
      ["patch", [gone, { body: "" }]],
      ["replace", [gone, row]],
      ["delete", [gone]],
      ["insert", ["reads", { ...row, _id: gone }]],
      ["insert", ["reads", { ...row, _creationTime: 1 }]],
      ["insert", ["reads", { run }]],
      ["insert", ["_storage", {}]],
      ["query", ["_storage"]],
    ];
    const told: unknown[] = [];
    for (const [name, args] of misuses)
      told.push(
        await untyped(ctx.db, name, args).then(
          () => "returned",
          (error: unknown) =>
            typeof error === "object" && error !== null && "data" in error
              ? { data: error.data }
              : { plain: String(error) },
        ),
      );
    return JSON.stringify(told);
  },
});

/** Whether `id` is one of `strays`, which a device refuses as the deployment does. */
export const straying = replicated.query({
  args: { id: v.string() },
  handler: async (ctx, { id }) =>
    (await untyped(ctx.db, "normalizeId", ["strays", id])) === null ? "foreign" : "named",
});

/** A read of `strays`, which a device refuses as the deployment does. */
export const strays = replicated.query({
  args: {},
  handler: async (ctx) => {
    const range = await untyped(ctx.db, "query", ["strays"]);
    if (typeof range !== "object" || range === null) return null;
    return (await untyped(range, "first", [])) === null ? null : "read";
  },
});

/** Moves row `from` of `run` to `to`, out of any range reading `from`. */
export const shift = replicated.mutation({
  args: { run: v.string(), from: v.number(), to: v.number() },
  handler: async (ctx, { run, from, to }) => {
    const row = await ctx.db
      .query("reads")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", from))
      .unique();
    if (row !== null) await ctx.db.patch(row._id, { n: to });
    return null;
  },
});

/**
 * The head row `id` as an object the handler builds, beside its detail's body (row 1 of its run):
 * a value naming the head's `_id` that is no stored row, as an application's view of a record
 * joined with what it holds elsewhere is.
 */
export const view = replicated.query({
  args: { id: v.id("reads") },
  handler: async (ctx, { id }) => {
    const head = await ctx.db.get(id);
    if (head === null) return null;
    const detail = await ctx.db
      .query("reads")
      .withIndex("by_run", (q) => q.eq("run", head.run).eq("n", 1))
      .unique();
    return { _id: head._id, run: head.run, detail: detail?.body ?? null };
  },
});

/** `same`, whatever it read: the one row 0 of `run`, a user, and the first row of the run it names. */
export const chained = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const user = await ctx.db
      .query("reads")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", 0))
      .unique();
    if (user !== null)
      await ctx.db
        .query("reads")
        .withIndex("by_run", (q) => q.eq("run", user.body))
        .first();
    return "same";
  },
});

/** `same`, whether the one row 0 of `run` was read or its handler caught that there are two. */
export const doubled = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    try {
      await ctx.db
        .query("reads")
        .withIndex("by_run", (q) => q.eq("run", run).eq("n", 0))
        .unique();
    } catch {}
    return "same";
  },
});

/** The body of the one row 0 of `run`, never the row, `none`, or `many` where the handler caught that
 * there are more. */
export const single = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    try {
      const row = await ctx.db
        .query("reads")
        .withIndex("by_run", (q) => q.eq("run", run).eq("n", 0))
        .unique();
      return row === null ? "none" : row.body;
    } catch {
      return "many";
    }
  },
});

/** Row 0 of `run`, a person looked up by their address, `null` unless their body is `shown`: one
 * nobody holds and one the caller may not see answer alike. */
export const looked = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const row = await ctx.db
      .query("reads")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", 0))
      .unique();
    return row?.body === "shown" ? row : null;
  },
});

/** The rows of `run` whose body is `shown`, those the caller may see. */
export const permitted = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const rows = await ctx.db
      .query("reads")
      .withIndex("by_run", (q) => q.eq("run", run))
      .collect();
    return rows.filter((row) => row.body === "shown");
  },
});

/** Whether row `id` stands. */
export const present = replicated.query({
  args: { id: v.id("reads") },
  handler: async (ctx, { id }) => (await ctx.db.get(id)) !== null,
});

/** `same`, having read row `id`. */
export const named = replicated.query({
  args: { id: v.id("reads") },
  handler: async (ctx, { id }) => {
    await ctx.db.get(id);
    return "same";
  },
});

/** The bodies of rows `ids`, each read by its id and none returned. */
export const bodies = replicated.query({
  args: { ids: v.array(v.id("reads")) },
  handler: async (ctx, { ids }) =>
    await Promise.all(ids.map(async (id) => (await ctx.db.get(id))?.body ?? null)),
});

/** Every row of `run`, read with no index. */
export const all = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) =>
    await ctx.db
      .query("reads")
      .filter((q) => q.eq(q.field("run"), run))
      .collect(),
});

/** The marker row 2 of `run`'s body, refused while it is absent. */
export const gated = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const marker = await ctx.db
      .query("reads")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", 2))
      .unique();
    if (marker === null) throw new ConvexError("gated");
    return marker.body;
  },
});

/** The first rows of `run` by `n`, which keep them held on a device watching it. */
export const listed = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) =>
    await ctx.db
      .query("reads")
      .withIndex("by_run", (q) => q.eq("run", run))
      .take(16),
});

/** Row `id` as stored. */
export const row = replicated.query({
  args: { id: v.id("reads") },
  handler: async (ctx, { id }) => await ctx.db.get(id),
});

/** The rows of `run` below `n` 10, which a row shifted to 10 or past leaves. */
export const under = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) =>
    await ctx.db
      .query("reads")
      .withIndex("by_run", (q) => q.eq("run", run).lt("n", 10))
      .collect(),
});

/** The first page of `run`'s rows below `n` 10, returned as the page's array and not its result. */
export const paged = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) =>
    (
      await ctx.db
        .query("reads")
        .withIndex("by_run", (q) => q.eq("run", run).lt("n", 10))
        .paginate({ cursor: null, numItems: 16 })
    ).page,
});

/** Refused while row `n` of `run` exists; its write moving the row away lifts the refusal. */
export const blocked = replicated.query({
  args: { run: v.string(), n: v.number() },
  handler: async (ctx, { run, n }) => {
    const row = await ctx.db
      .query("reads")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", n))
      .first();
    if (row !== null) throw new ConvexError("blocked");
    return "clear";
  },
});

/**
 * Whether row `n` of `run` exists, the row itself never returned: the device holds no query that
 * returns it, so its answer discloses the boolean alone (docs/spec/sync/pages.yaml, Unreturned).
 */
export const exists = replicated.query({
  args: { run: v.string(), n: v.number() },
  handler: async (ctx, { run, n }) =>
    (await ctx.db
      .query("reads")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", n))
      .first()) !== null,
});

/**
 * `"off"` until row 0 of `run` holds `on`, then how many of `run`'s rows from `n` 5 stand, none
 * returned: a write of row 0 turns the run to a range a run before it never read.
 */
export const flagged = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const flag = await ctx.db
      .query("reads")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", 0))
      .unique();
    if (flag?.body !== "on") return "off";
    return (
      await ctx.db
        .query("reads")
        .withIndex("by_run", (q) => q.eq("run", run).gte("n", 5))
        .take(16)
    ).length;
  },
});

/**
 * Row 0 of `run` whole, and how many of `run`'s rows from `n` 5 stand once it holds `on`, 0 before:
 * a write of row 0 turns the run to a range a run before it never read.
 */
export const counted = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const flag = await ctx.db
      .query("reads")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", 0))
      .unique();
    if (flag?.body !== "on") return { flag, count: 0 };
    const count = (
      await ctx.db
        .query("reads")
        .withIndex("by_run", (q) => q.eq("run", run).gte("n", 5))
        .take(16)
    ).length;
    return { flag, count };
  },
});

/** As `counted`, refused once row 0 holds `on` and no row from `n` 5 stands. */
export const counting = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const flag = await ctx.db
      .query("reads")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", 0))
      .unique();
    if (flag?.body !== "on") return { flag, count: 0 };
    const count = (
      await ctx.db
        .query("reads")
        .withIndex("by_run", (q) => q.eq("run", run).gte("n", 5))
        .take(16)
    ).length;
    if (count === 0) throw new ConvexError("uncounted");
    return { flag, count };
  },
});

/** The first two rows of `run` below `n` 5 whole, and whether one stands from 5, which none returns. */
export const headed = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const rows = await ctx.db
      .query("reads")
      .withIndex("by_run", (q) => q.eq("run", run).lt("n", 5))
      .take(2);
    const next = await ctx.db
      .query("reads")
      .withIndex("by_run", (q) => q.eq("run", run).gte("n", 5))
      .first();
    return { rows, more: next !== null };
  },
});

/** The newest row of `run` by `n`, read and then refused, so each insert reruns it over another
 * row; refused with `data` when named. */
export const thrown = replicated.query({
  args: { run: v.string(), data: v.optional(v.any()) },
  handler: async (ctx, { run, data }) => {
    const row = await ctx.db
      .query("reads")
      .withIndex("by_run", (q) => q.eq("run", run))
      .order("desc")
      .first();
    throw new ConvexError(data ?? (row === null ? "empty" : "thrown"));
  },
});

/** Whether `run` has a row among its first ten, none returned. */
export const any = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) =>
    (
      await ctx.db
        .query("reads")
        .withIndex("by_run", (q) => q.eq("run", run))
        .take(10)
    ).length > 0,
});

/** Row `n` of `run` whole, or only its `_id` and body once that body is `short`. */
export const shaped = replicated.query({
  args: { run: v.string(), n: v.number() },
  handler: async (ctx, { run, n }) => {
    const row = await ctx.db
      .query("reads")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", n))
      .unique();
    if (row === null || row.body !== "short") return row;
    return { _id: row._id, body: row.body };
  },
});

/** How many of the first `count` rows of `run` exist. */
export const heavy = replicated.query({
  args: { run: v.string(), count: v.number() },
  handler: async (ctx, { run, count }) =>
    (
      await ctx.db
        .query("reads")
        .withIndex("by_run", (q) => q.eq("run", run))
        .take(count)
    ).length,
});

/**
 * `bytesRead` as this query's metrics show it after a page of 8 rows of `run` and a read of `take`
 * of them, the page `first` or last.
 */
export const totals = replicated.query({
  args: { run: v.string(), take: v.number(), first: v.boolean() },
  handler: async (ctx, { run, take, first }) => {
    const rows = () => ctx.db.query("reads").withIndex("by_run", (q) => q.eq("run", run));
    const page = () => rows().paginate({ cursor: null, numItems: 8 });
    if (first) await page();
    await rows().take(take);
    if (!first) await page();
    return (await ctx.meta.getTransactionMetrics()).bytesRead;
  },
});

const pagedRef = makeFunctionReference<"query", { run: string }, unknown[]>("reads:paged");

/** How many rows `paged` answers a nested call handed `documentsRead`. */
export const handed = replicated.query({
  args: { run: v.string(), documentsRead: v.number() },
  handler: async (ctx, { run, documentsRead }): Promise<number> =>
    (await ctx.runQuery(pagedRef, { run }, { transactionLimits: { documentsRead } })).length,
});

/** Parent `n` of `run`, `status` its own, and its first child holding `body`: a space and its name. */
export const place = replicated.mutation({
  args: { run: v.string(), n: v.number(), status: v.string(), body: v.string() },
  handler: async (ctx, { run, n, status, body }) => {
    const parent = await ctx.db.insert("parents", { run, n, status });
    await ctx.db.insert("children", { run, parent, body });
    return parent;
  },
});

/** As `place`, refused where the run holds parent 0. */
export const lone = replicated.mutation({
  args: { run: v.string(), n: v.number(), status: v.string(), body: v.string() },
  handler: async (ctx, { run, n, status, body }) => {
    const first = await ctx.db
      .query("parents")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", 0))
      .unique();
    if (first !== null) throw new ConvexError("held");
    const parent = await ctx.db.insert("parents", { run, n, status });
    await ctx.db.insert("children", { run, parent, body });
    return parent;
  },
});

/** One more child of `parent`, its newest: a block written last. */
export const put = replicated.mutation({
  args: { run: v.string(), parent: v.id("parents"), body: v.string() },
  handler: async (ctx, { run, parent, body }) =>
    await ctx.db.insert("children", { run, parent, body }),
});

/** Deletes parent `n` of `run`. */
export const unplace = replicated.mutation({
  args: { run: v.string(), n: v.number() },
  handler: async (ctx, { run, n }) => {
    const row = await ctx.db
      .query("parents")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", n))
      .unique();
    if (row !== null) await ctx.db.delete(row._id);
    return null;
  },
});

/** Parent `n` of `run` given `status`. */
export const turn = replicated.mutation({
  args: { run: v.string(), n: v.number(), status: v.string() },
  handler: async (ctx, { run, n, status }) => {
    const row = await ctx.db
      .query("parents")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", n))
      .unique();
    if (row !== null) await ctx.db.patch(row._id, { status });
    return null;
  },
});

/** Each parent of `run` whole beside its children whole: a person's spaces and their names. */
export const spaced = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const parents = await ctx.db
      .query("parents")
      .withIndex("by_run", (q) => q.eq("run", run))
      .take(16);
    return await Promise.all(
      parents.map(async (row) => ({
        row,
        under: await ctx.db
          .query("children")
          .withIndex("by_parent", (q) => q.eq("parent", row._id))
          .take(16),
      })),
    );
  },
});

/** Each parent of `run` whole beside its newest child's body, the child never returned: a page and its last edit. */
export const labelled = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const parents = await ctx.db
      .query("parents")
      .withIndex("by_run", (q) => q.eq("run", run))
      .take(16);
    return await Promise.all(
      parents.map(async (row) => {
        const last = await ctx.db
          .query("children")
          .withIndex("by_parent", (q) => q.eq("parent", row._id))
          .order("desc")
          .first();
        return { row, under: last?.body ?? null };
      }),
    );
  },
});

/** Parents 0 and 1 of `run` and, once 0 is `on`, the children under 1. */
async function pointing(ctx: QueryCtx, run: string) {
  const parent = async (n: number) =>
    await ctx.db
      .query("parents")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", n))
      .unique();
  const [flag, row] = [await parent(0), await parent(1)];
  if (flag?.status !== "on" || row === null) return { flag, row, under: [] };
  const under = await ctx.db
    .query("children")
    .withIndex("by_parent", (q) => q.eq("parent", row._id))
    .take(16);
  return { flag, row, under };
}

/** Parents 0 and 1 of `run`, and how many children the second has once the first is `on`, 0 before: a
 * write of the first turns the run to a range under the second's id. */
export const pointed = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const { under, ...rest } = await pointing(ctx, run);
    return { ...rest, under: under.length };
  },
});

/** As `pointed`, the children whole. */
export const opened = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) => await pointing(ctx, run),
});

/** Parent `parent` whole and its children whole, none read where it is gone: a page and its blocks. */
export const nested = replicated.query({
  args: { run: v.string(), parent: v.id("parents") },
  handler: async (ctx, { parent }) => {
    const row = await ctx.db.get(parent);
    if (row === null) return null;
    const under = await ctx.db
      .query("children")
      .withIndex("by_parent", (q) => q.eq("parent", parent))
      .take(16);
    return { row, under };
  },
});

/** As `nested`, its parent found by `n`. */
export const found = replicated.query({
  args: { run: v.string(), n: v.number() },
  handler: async (ctx, { run, n }) => {
    const row = await ctx.db
      .query("parents")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", n))
      .unique();
    if (row === null) return null;
    const under = await ctx.db
      .query("children")
      .withIndex("by_parent", (q) => q.eq("parent", row._id))
      .take(16);
    return { row, under };
  },
});

/** The titles of `run` that `query` matches, whole. */
export const matched = replicated.query({
  args: { run: v.string(), query: v.string() },
  handler: async (ctx, { run, query }) =>
    await ctx.db
      .query("titles")
      .withSearchIndex("search_title", (q) => q.search("title", query).eq("run", run))
      .take(16),
});

/** Every row of `run` whole, 1,000 to an array, since an array holds at most 8,192. */
export const wide = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const rows = await ctx.db
      .query("reads")
      .withIndex("by_run", (q) => q.eq("run", run))
      .collect();
    return Array.from({ length: Math.ceil(rows.length / 1_000) }, (_, at) =>
      rows.slice(at * 1_000, (at + 1) * 1_000),
    );
  },
});

/** The first two rows of `run` whole: a list that ends in `take`. */
export const topped = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) =>
    await ctx.db
      .query("reads")
      .withIndex("by_run", (q) => q.eq("run", run))
      .take(2),
});

/** Each row of `run` whole up to the first whose body is `done`: a stream its handler leaves. */
export const streamed = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const rows = [];
    for await (const row of ctx.db.query("reads").withIndex("by_run", (q) => q.eq("run", run))) {
      rows.push(row);
      if (row.body === "done") break;
    }
    return rows;
  },
});

/** As `put`, refused where the run holds a title, which no device query returns. */
export const shut = replicated.mutation({
  args: { run: v.string(), parent: v.id("parents"), body: v.string() },
  handler: async (ctx, { run, parent, body }) => {
    const title = await ctx.db
      .query("titles")
      .withIndex("by_run", (q) => q.eq("run", run))
      .first();
    if (title !== null) throw new ConvexError("shut");
    return await ctx.db.insert("children", { run, parent, body });
  },
});

/** The refused writes of child `row` the device keeps, by origin. */
export const refusals = replicated.query({
  args: { row: v.id("children") },
  handler: async (ctx, { row }) =>
    (await history.list(ctx, row, { numItems: 16, cursor: null })).page.map(({ origin }) => origin),
});

/** Parents 0 and 1 of `run`: with 0 `on` the children under 1, and otherwise row `row` as a list of
 * the run and as a `get` hold it, those children too where only one of the two does. */
export const agreed = replicated.query({
  args: { run: v.string(), row: v.id("reads") },
  handler: async (ctx, { run, row }) => {
    const parent = async (n: number) =>
      await ctx.db
        .query("parents")
        .withIndex("by_run", (q) => q.eq("run", run).eq("n", n))
        .unique();
    const [flag, over] = [await parent(0), await parent(1)];
    const listed =
      flag?.status === "on"
        ? []
        : await ctx.db
            .query("reads")
            .withIndex("by_run", (q) => q.eq("run", run))
            .take(16);
    const got = flag?.status === "on" ? null : await ctx.db.get(row);
    const same = listed.some(({ _id }) => _id === row) === (got !== null);
    if (over === null || (flag?.status !== "on" && same)) return { flag, over, listed, got };
    const under = await ctx.db
      .query("children")
      .withIndex("by_parent", (q) => q.eq("parent", over._id))
      .take(16);
    return { flag, over, under };
  },
});

/** A savepoint of child `row`. */
export const save = replicated.mutation({
  args: { run: v.string(), row: v.id("children") },
  handler: async (ctx, { row }) => {
    await history.create(ctx, row);
    return null;
  },
});

/** As `opened`, beside child `row` and its revisions, whole. */
export const saved = replicated.query({
  args: { run: v.string(), row: v.id("children") },
  handler: async (ctx, { run, row }) => {
    const { page } = await history.list(ctx, row, { numItems: 16, cursor: null });
    return { child: await ctx.db.get(row), ...(await pointing(ctx, run)), saved: page };
  },
});

export const experimental_reuseContext = true;

const walkedPastRef = makeFunctionReference<"query", { run: string }, [string, number]>(
  "reads:walkedPast",
);

/** The run's rows collected and the refusal caught, then a walk that yields no row. */
export const walkedPast = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }): Promise<[string, number]> => {
    const walk = (of: string) =>
      ctx.db
        .query("reads")
        .withIndex("by_run", (q) => q.eq("run", of))
        .collect();
    const refused = await walk(run).then(
      () => "read",
      (error: unknown) => String(error),
    );
    return [refused, (await walk(`${run}/none`)).length];
  },
});

/** {@link walkedPast} in a call handed no document to read. */
export const handedNone = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }): Promise<[string, number]> =>
    await ctx.runQuery(walkedPastRef, { run }, { transactionLimits: { documentsRead: 0 } }),
});

const failing = makeFunctionReference<"mutation", { fails: boolean }, null>("mistakes:failed");

/** The database queries a nested call that threw spent, then what a second call of its module did. */
export const charged = replicated.mutation({
  args: {},
  handler: async (ctx) => {
    const used = async () => (await ctx.meta.getTransactionMetrics()).databaseQueries.used;
    const before = await used();
    await ctx.runMutation(failing, { fails: true }).catch(() => null);
    const thrown = (await used()) - before;
    await ctx.runMutation(failing, { fails: false });
    return [thrown, (await used()) - before - thrown];
  },
});
