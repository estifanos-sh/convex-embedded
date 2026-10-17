import { type GenericId, type Value, v } from "convex/values";

import { Apps } from "../../walker/apps";
import { replicated, revisions } from "./embedded";

// The `kinds` product check (`bench/checks.ts`): `crates/sequence/examples/kinds/apps.rs`'s edit mix, each edit
// a replicated mutation that reads one field of the run's row, applies the mix's mutation to it
// and writes it back, as an application's handler is a function of its base and arguments.

/** The fields of the nested document, each a kind declared inside it. */
const NESTED = { list: "list", tree: "tree", cell: "cell" } as const;

const history = revisions("kinds");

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
      map: {},
      nested: {},
      page: {},
    }),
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
 * plain-value list of the run's note ids (`e.list(v.id("notes"))`): the mix's values
 * (`Apps.IDS`) name the run's notes in order.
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
    const [p0 = 0, p1 = 0, p2 = 0, p3 = 0] = params;
    const numbers = [p0, p1, p2, p3] as const;
    if (kind === "ids") {
      const pool = (
        await ctx.db
          .query("notes")
          .withIndex("by_run", (q) => q.eq("run", run))
          .take(6)
      ).map((note) => note._id);
      const named = (row.nested.ids ?? []).map((id) => Apps.IDS[pool.indexOf(id)] ?? null);
      const next = Apps.mutate(kind, named, numbers) as string[];
      const ids = next.map((name) => pool[Apps.IDS.indexOf(name)] as GenericId<"notes">);
      await ctx.db.patch(row._id, { nested: { ...row.nested, ids } });
      return await ctx.db.get(row._id);
    }
    if (kind in NESTED) {
      const key = kind as keyof typeof NESTED;
      const held = (row.nested[key] ?? (key === "cell" ? null : [])) as Value;
      const next = Apps.mutate(kind, held, numbers);
      await ctx.db.patch(row._id, { nested: { ...row.nested, [key]: next } as never });
      return await ctx.db.get(row._id);
    }
    const field = kind === "doc" ? "page" : kind;
    if (!["text", "rich", "count", "set", "map", "page"].includes(field))
      throw new Error(`unknown kind ${kind}`);
    const held = row[field as "text"] as Value;
    await ctx.db.patch(row._id, { [field]: Apps.mutate(kind, held, numbers) } as never);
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

// Convex keeps this module's evaluated context for the next call it serves, so a warm call
// evaluates no module (the embedded server and its engine); the module keeps no state.
export const experimental_reuseContext = true;
