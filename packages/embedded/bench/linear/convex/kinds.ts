import { makeFunctionReference, paginationOptsValidator } from "convex/server";
import { type GenericId, type Value, v } from "convex/values";

import { Apps } from "../../walker/apps";
import { replicated, revisions } from "./_embedded/kinds";
import type { Rollback } from "../../../../../docs/spec/mutations/nested.yaml";
import type { Owned } from "../../../../../docs/spec/mutations/replay.yaml";

/**
 * The `kinds` product check (`bench/checks.ts`): `crates/bench/src/merge/apps.rs`'s edit mix, each
 * edit a replicated mutation that reads one field of the run's row, applies the mix's mutation to
 * it and writes it back, as an application's handler is a function of its base and arguments. Each
 * edit writes through a nested mutation, after one that writes and throws, which it catches: the
 * record holds the nested call's writes and none of the thrown one's ({@link Rollback}).
 */

/** The fields of the nested document, each a kind declared inside it. */
const NESTED = { list: "list", tree: "tree", cell: "cell" } as const;

const history = revisions("kinds");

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

const appended = makeFunctionReference<"mutation", { id: GenericId<"kinds">; suffix: string }>(
  "kinds:append",
);

/** Appends `suffix` to the row's text as its handler read it: `nestedAppend`'s nested call. */
export const append = replicated.internalMutation({
  args: { id: v.id("kinds"), suffix: v.string() },
  handler: async (ctx, { id, suffix }) => {
    const row = await ctx.db.get(id);
    if (row === null) throw new Error(`no kinds row ${id}`);
    await ctx.db.patch(id, { text: row.text + suffix });
  },
});

/** A record whose only read and write of the text is its nested call's (`heads nested`). */
export const nestedAppend = replicated.mutation({
  args: { id: v.id("kinds"), suffix: v.string() },
  handler: async (ctx, { id, suffix }) => {
    await ctx.runMutation(appended, { id, suffix });
  },
});

export const put = replicated.mutation({
  args: { id: v.id("kinds"), field: v.string(), value: v.any() },
  handler: async (ctx, { id, field, value }) => {
    await ctx.db.patch(id, { [field]: value } as never);
  },
});

/** `put` in a transaction held open by `spin` loop steps, so writes commit inside it. */
export const held = replicated.mutation({
  args: { id: v.id("kinds"), field: v.string(), value: v.any(), spin: v.number() },
  handler: async (ctx, { id, field, value, spin }) => {
    let spun = 0;
    for (let at = 0; at < spin; at += 1) spun = (spun + at) % 7;
    await ctx.db.patch(id, { [field]: value } as never);
    return spun;
  },
});

export const drop = replicated.mutation({
  args: { id: v.id("kinds") },
  handler: (ctx, { id }) => ctx.db.delete(id),
});

export const derive = replicated.mutation({
  args: { id: v.id("kinds"), hidden: v.id("kinds") },
  handler: async (ctx, { id, hidden }) => {
    const [row, other] = await Promise.all([ctx.db.get(id), ctx.db.get(hidden)]);
    if (row === null || other === null) throw new Error("no row");
    await ctx.db.patch(id, { derived: row.text });
  },
});

export const spread = replicated.mutation({
  args: { id: v.id("kinds"), cell: v.string() },
  handler: async (ctx, { id, cell }) => {
    const row = await ctx.db.get(id);
    if (row === null) throw new Error("no row");
    await ctx.db.patch(id, { nested: { ...row.nested, cell } });
  },
});

export const presence = replicated.mutation({
  args: { id: v.id("kinds") },
  handler: async (ctx, { id }) => {
    const row = await ctx.db.get(id);
    if (row === null) throw new Error("no row");
    await ctx.db.patch(id, {
      nested: { ...row.nested, cell: row.nested.list === undefined ? "absent" : "present" },
    });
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
 * A record past 256 commands, its caller adding 200 set members and its nested call 100 more:
 * each half fits, and the whole is refused `limitExceeded`, writing nothing.
 */
export const bound = replicated.mutation({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const row = await ctx.db
      .query("kinds")
      .withIndex("by_run", (q) => q.eq("run", run))
      .first();
    if (row === null) throw new Error(`no kinds row for ${run}`);
    const members = Array.from({ length: 300 }, (_, at) => 1_000_000_000 + at);
    await ctx.db.patch(row._id, { set: [...row.set, ...members.slice(0, 200)] });
    await ctx.runMutation(written, { id: row._id, field: "set", value: [...row.set, ...members] });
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
        tree: Array.from({ length: tree }, (_, at) => ({ v: at, children: [] })),
      },
      page: {},
    });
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
      page: { owned: [{ owner: first, children: [{ owner: second, children: [] }] }] },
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

export const row = replicated.query({
  args: { id: v.id("kinds") },
  handler: (ctx, { id }) => ctx.db.get(id),
});

export const listed = replicated.query({
  args: { run: v.string() },
  handler: (ctx, { run }) =>
    ctx.db
      .query("kinds")
      .withIndex("by_run", (q) => q.eq("run", run))
      .collect(),
});

export const paged = replicated.query({
  args: { run: v.string(), note: v.id("kinds"), paginationOpts: paginationOptsValidator },
  handler: async (ctx, { run, note, paginationOpts }) => ({
    ...(await ctx.db
      .query("kinds")
      .withIndex("by_run", (q) => q.eq("run", run))
      .paginate(paginationOpts)),
    note: await ctx.db.get(note),
  }),
});

export const nested = replicated.query({
  args: { run: v.string(), note: v.id("kinds"), paginationOpts: paginationOptsValidator },
  handler: async (ctx, { run, note, paginationOpts }) => ({
    ...(await ctx.db
      .query("kinds")
      .withIndex("by_run", (q) => q.eq("run", run))
      .paginate(paginationOpts)),
    notes: [{ note: await ctx.db.get(note) }],
  }),
});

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

/** Each rejected revision of the run's row, as the device archived it. */
export const archive = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const row = await ctx.db
      .query("kinds")
      .withIndex("by_run", (q) => q.eq("run", run))
      .first();
    if (row === null) return [];
    const images: unknown[] = [];
    for (let cursor: string | null = null, done = false; !done;) {
      const listed = await history.list(ctx, row._id, { numItems: 256, cursor });
      for (const revision of listed.page)
        if (revision.origin === "rejected") images.push(revision.value ?? null);
      cursor = listed.continueCursor;
      done = listed.isDone;
    }
    return images;
  },
});

/** A note inserted and its id appended to the row's `nested.ids` (`bench/walker/fieldcut.ts`). */
export const adopt = replicated.mutation({
  args: { id: v.id("kinds"), run: v.string() },
  handler: async (ctx, { id, run }) => {
    const row = await ctx.db.get(id);
    if (row === null) throw new Error(`kinds row ${id} not found`);
    const note = await ctx.db.insert("notes", {
      body: { text: "", marks: [] },
      plain: "",
      doc: {},
      run,
    });
    await ctx.db.patch(id, { nested: { ...row.nested, ids: [...(row.nested.ids ?? []), note] } });
    return null;
  },
});
