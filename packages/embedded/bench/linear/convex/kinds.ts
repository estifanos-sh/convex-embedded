import { makeFunctionReference, paginationOptsValidator } from "convex/server";
import { type GenericId, type Value, v } from "convex/values";

import { e } from "@estifanos-sh/convex-embedded/values";

import { Apps } from "../../walker/apps";
import { MARKED, marked } from "../marked";
import { replicated } from "./_embedded/kinds";
import type { Rollback } from "../../../../../docs/spec/mutations/nested.yaml";
import type { Owned } from "../../../../../docs/spec/mutations/replay.yaml";

/**
 * The `kinds` product check (`bench/checks.ts`): `bench/walker/apps.ts`'s edit mix, each
 * edit a replicated mutation that reads one field of the run's row, applies the mix's mutation to
 * it and writes it back, as an application's handler is a function of its base and arguments. Each
 * edit writes through a nested mutation, after one that writes and throws, which it catches: the
 * record holds the nested call's writes and none of the thrown one's ({@link Rollback}).
 */

/** The fields of the nested document, each a kind declared inside it. */
const NESTED = { list: "list", tree: "tree", cell: "cell" } as const;

/** {@link Owned}: changes a value the handler read or wrote in place, which stores and answers nothing. */
const scribble = (held: unknown): void => {
  if (Array.isArray(held)) held.push(null);
  else if (typeof held === "object" && held !== null && !(held instanceof ArrayBuffer))
    Reflect.set(held, "scribbled", null);
};

/** The run's one row of every kind, empty. */
export const seed = replicated.mutation({
  args: { run: v.string() },
  handler: (ctx, { run }) =>
    ctx.db.insert("kinds", {
      run,
      text: "",
      rich: { text: "", marks: [] },
      count: 0,
      set: [],
      order: [],
      map: {},
      nested: {},
      page: {},
    }),
});

const written = makeFunctionReference<
  "mutation",
  { id: GenericId<"kinds">; field: string; value: unknown }
>("kinds:write");

/** Writes one field of the run's row: `edit`'s nested call, whose write joins its caller's record. */
export const write = replicated.internalMutation({
  args: { id: v.id("kinds"), field: v.string(), value: v.any() },
  handler: async (ctx, { id, field, value }) => {
    await ctx.db.patch(id, { [field]: value } as never);
    scribble(value);
  },
});

/**
 * Fields of the row written whole, each its argument declares save `deep`, from a handler that also reads the
 * note `by`: a device that was not handed the note cannot run it, so the deployment decides the call.
 */
export const put = replicated.mutation({
  args: {
    id: v.id("kinds"),
    by: v.id("notes"),
    text: v.optional(e.text()),
    set: v.optional(e.set(v.number())),
    order: v.optional(e.list(v.id("notes"))),
    deep: v.optional(v.any()),
    map: v.optional(
      e.object(
        v.object({
          a: v.optional(v.number()),
          b: v.optional(v.number()),
          c: v.optional(v.number()),
        }),
      ),
    ),
  },
  handler: async (ctx, { id, by, ...fields }) => {
    if ((await ctx.db.get(by)) === null) throw new Error(`note ${by} not found`);
    await ctx.db.patch(id, fields);
    return null;
  },
});

/**
 * Appends `mark` to the row's plain text from a handler that reads the note `by`, as {@link put}
 * does: the row tells how often, and in what order, the deployment ran it.
 */
export const mark = replicated.mutation({
  args: { id: v.id("kinds"), by: v.id("notes"), mark: v.string() },
  handler: async (ctx, { id, by, mark }) => {
    if ((await ctx.db.get(by)) === null) throw new Error(`note ${by} not found`);
    const row = await ctx.db.get(id);
    if (row === null) throw new Error(`kinds ${id} not found`);
    await ctx.db.patch(id, { derived: `${row.derived ?? ""}${mark}` });
    return null;
  },
});

/** The columns of {@link lay}, each a kind a device holds in chunks. */
const LAID = {
  text: v.optional(e.text()),
  rich: v.optional(e.rich()),
  count: v.optional(e.count()),
  set: v.optional(e.set(v.number())),
  order: v.optional(e.list(v.id("notes"))),
  map: v.optional(
    e.object(
      v.object({
        a: v.optional(v.number()),
        b: v.optional(v.number()),
        c: v.optional(v.number()),
        d: v.optional(v.number()),
        e: v.optional(v.number()),
      }),
    ),
  ),
  nested: v.optional(
    e.object(
      v.object({
        list: v.optional(e.list(v.object({ n: v.number(), v: v.number() }))),
        tree: v.optional(e.tree(v.object({ v: v.number() }))),
      }),
    ),
  ),
};

/** Columns of the row written whole, each from an argument its validator declares by its kind. */
export const lay = replicated.mutation({
  args: { id: v.id("kinds"), ...LAID },
  handler: async (ctx, { id, ...fields }) => {
    await ctx.db.patch(id, fields);
    return null;
  },
});

/** `mark` added to the row's column of `kind` by a handler that reads it (`Marked`). */
export const press = replicated.mutation({
  args: MARKED,
  handler: async (ctx, { id, ...at }) => {
    const row = await ctx.db.get(id);
    if (row === null) throw new Error(`kinds ${id} not found`);
    await ctx.db.patch(id, marked(row, at));
    return null;
  },
});

/** Writes the run's row and throws: `edit` catches it, and every replica undoes its writes. */
export const spoil = replicated.internalMutation({
  args: { id: v.id("kinds") },
  handler: async (ctx, { id }) => {
    const row = await ctx.db.get(id);
    if (row !== null)
      await ctx.db.patch(id, { count: row.count + 1_000_000, text: `${row.text}!` });
    throw new Error("spoiled");
  },
});

/**
 * Appends `count` items to the run's nested list, as an application's handler appends to a list it
 * read: the `hosted-list` check calls it as a client's direct call, a hosted write.
 */
export const grow = replicated.mutation({
  args: { run: v.string(), count: v.number() },
  handler: async (ctx, { run, count }) => {
    const row = await ctx.db
      .query("kinds")
      .withIndex("by_run", (q) => q.eq("run", run))
      .first();
    if (row === null) throw new Error(`no kinds row for ${run}`);
    const list = row.nested.list ?? [];
    const added = Array.from({ length: count }, (_, at) => ({
      n: list.length + at,
      v: (list.length + at) % 250,
    }));
    await ctx.db.patch(row._id, { nested: { ...row.nested, list: [...list, ...added] } });
    return list.length + count;
  },
});

export const fill = replicated.mutation({
  args: { run: v.string(), list: v.number(), tree: v.number() },
  handler: async (ctx, { run, list, tree }) => {
    await ctx.db.insert("kinds", {
      run,
      text: "",
      rich: { text: "", marks: [] },
      count: 0,
      set: [],
      order: [],
      map: {},
      nested: {
        list: Array.from({ length: list }, (_, at) => ({ n: at, v: at % 250 })),
        tree: Array.from({ length: tree }, (_, at) => ({ v: at })),
      },
      page: {},
    });
    return null;
  },
});

/**
 * `runs` runs under `run`, each one row holding a tree of three items and, in a run of its own, a
 * control row whose `derived` reads `m`.
 */
export const stand = replicated.mutation({
  args: { run: v.string(), from: v.number(), runs: v.number() },
  handler: async (ctx, { run, from, runs }) => {
    const empty = {
      text: "",
      rich: { text: "", marks: [] },
      count: 0,
      set: [],
      order: [],
      map: {},
    };
    for (let at = from; at < from + runs; at += 1) {
      await ctx.db.insert("kinds", {
        ...empty,
        run: `${run}:${at}:ctl`,
        derived: "m",
        nested: {},
        page: {},
      });
      await ctx.db.insert("kinds", {
        ...empty,
        run: `${run}:${at}`,
        nested: { tree: [{ v: 0 }, { v: 1 }, { v: 2 }] },
        page: {},
      });
    }
    return [];
  },
});

/** The run's row whole, beside the `derived` alone of its control row, which it returns none of. */
export const labeled = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const control = await ctx.db
      .query("kinds")
      .withIndex("by_run", (q) => q.eq("run", `${run}:ctl`))
      .first();
    const row = await ctx.db
      .query("kinds")
      .withIndex("by_run", (q) => q.eq("run", run))
      .first();
    return { row, label: control?.derived ?? null };
  },
});

/** One more item at the end of the tree of the run's row, as a handler appends a page to its space's tree. */
export const branch = replicated.mutation({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const row = await ctx.db
      .query("kinds")
      .withIndex("by_run", (q) => q.eq("run", run))
      .first();
    if (row === null) throw new Error(`no kinds row for ${run}`);
    const tree = row.nested.tree ?? [];
    await ctx.db.patch(row._id, { nested: { ...row.nested, tree: [...tree, { v: tree.length }] } });
    return null;
  },
});

/** Two notes and an empty row of every kind: `staff`'s base (`owners` check). */
export const own = replicated.mutation({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const note = async (plain: string) =>
      await ctx.db.insert("notes", { body: { text: "", marks: [] }, plain, doc: {}, run });
    const first = await note("first");
    const second = await note("second");
    const row = await ctx.db.insert("kinds", {
      run,
      text: "",
      rich: { text: "", marks: [] },
      count: 0,
      set: [],
      order: [],
      map: {},
      nested: {},
      page: {},
    });
    return { row, first, second };
  },
});

/** A list item naming both notes, under keys objects sort another way, and a tree naming them. */
export const staff = replicated.mutation({
  args: { id: v.id("kinds"), first: v.id("notes"), second: v.id("notes") },
  handler: async (ctx, { id, first, second }) => {
    await ctx.db.patch(id, {
      nested: { staffed: [{ owner: first, editors: [second] }] },
      page: { owned: [{ owner: first }, { owner: second, parent: 0 }] },
    });
  },
});

/** The run's row, whole: what a device holds and what its checks compare. */
export const get = replicated.query({
  args: { run: v.string() },
  handler: (ctx, { run }) =>
    ctx.db
      .query("kinds")
      .withIndex("by_run", (q) => q.eq("run", run))
      .first(),
});

export const listed = replicated.query({
  args: { run: v.string() },
  handler: (ctx, { run }) =>
    ctx.db
      .query("kinds")
      .withIndex("by_run", (q) => q.eq("run", run))
      .collect(),
});

/** The run's rows a page at a time (`bench/stale.ts`). */
export const paged = replicated.query({
  args: { run: v.string(), paginationOpts: paginationOptsValidator },
  handler: (ctx, { run, paginationOpts }) =>
    ctx.db
      .query("kinds")
      .withIndex("by_run", (q) => q.eq("run", run))
      .paginate(paginationOpts),
});

/** The run's `watch` rows a page at a time, beside `notes` read by id. */
export const slots = replicated.query({
  args: { run: v.string(), notes: v.array(v.id("watch")), paginationOpts: paginationOptsValidator },
  handler: async (ctx, { run, notes, paginationOpts }) => ({
    ...(await ctx.db
      .query("watch")
      .withIndex("by_run", (q) => q.eq("run", run))
      .paginate(paginationOpts)),
    notes: Object.fromEntries(
      await Promise.all(notes.map(async (id, at) => [`n${at}`, await ctx.db.get(id)] as const)),
    ),
  }),
});

/**
 * The run's notes whole, as an `ids` edit reads them: a device holding this query holds the notes
 * and every collaborative field of theirs, which a mutation reading a note builds.
 */
export const notes = replicated.query({
  args: { run: v.string() },
  handler: (ctx, { run }) =>
    ctx.db
      .query("notes")
      .withIndex("by_run", (q) => q.eq("run", run))
      .take(6),
});

/**
 * One edit of `kind` with the mix's four numbers; answers the row as it wrote it. `ids` is the
 * plain-value list of the run's note ids (`e.list(v.id("notes"))`) nested in a document, `order`
 * the same list as a field of its own: the mix's values (`Apps.IDS`) name the run's notes in order.
 */
export const edit = replicated.mutation({
  args: {
    run: v.string(),
    kind: v.string(),
    params: v.array(v.number()),
  },
  handler: async (ctx, { run, kind, params }) => {
    const row = await ctx.db
      .query("kinds")
      .withIndex("by_run", (q) => q.eq("run", run))
      .first();
    if (row === null) throw new Error(`no kinds row for ${run}`);
    try {
      await ctx.runMutation(makeFunctionReference<"mutation">("kinds:spoil"), { id: row._id });
    } catch (error) {
      if (!String(error).includes("spoiled")) throw error;
    }
    const [p0 = 0, p1 = 0, p2 = 0, p3 = 0] = params;
    const numbers = [p0, p1, p2, p3] as const;
    if (kind === "ids" || kind === "order") {
      const pool = (
        await ctx.db
          .query("notes")
          .withIndex("by_run", (q) => q.eq("run", run))
          .take(6)
      ).map((note) => note._id);
      const held = kind === "ids" ? (row.nested.ids ?? []) : row.order;
      const named = held.map((id) => Apps.IDS[pool.indexOf(id)] ?? null);
      const next = Apps.mutate("ids", named, numbers) as string[];
      const ids = next.map((name) => pool[Apps.IDS.indexOf(name)] as GenericId<"notes">);
      await ctx.runMutation(
        written,
        kind === "ids"
          ? { id: row._id, field: "nested", value: { ...row.nested, ids } }
          : { id: row._id, field: "order", value: ids },
      );
      scribble(held);
      return await ctx.db.get(row._id);
    }
    if (kind in NESTED) {
      const key = kind as keyof typeof NESTED;
      const held = (row.nested[key] ?? (key === "cell" ? null : [])) as Value;
      const next = Apps.mutate(kind, held, numbers);
      await ctx.runMutation(written, {
        id: row._id,
        field: "nested",
        value: { ...row.nested, [key]: next },
      });
      scribble(row.nested);
      return await ctx.db.get(row._id);
    }
    const field = kind === "doc" ? "page" : kind;
    if (!["text", "rich", "count", "set", "map", "page"].includes(field))
      throw new Error(`unknown kind ${kind}`);
    const held = row[field as "text"] as Value;
    await ctx.runMutation(written, { id: row._id, field, value: Apps.mutate(kind, held, numbers) });
    scribble(held);
    return await ctx.db.get(row._id);
  },
});

export const experimental_reuseContext = true;
