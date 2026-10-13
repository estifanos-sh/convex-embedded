import { v } from "convex/values";

import { Apps } from "../../../src/sequence/kinds/apps";
import type { Value } from "../../../src/sequence/kinds/value";
import { replicated, revisions } from "./embedded";

// The `kinds` product check (`bench/checks.ts`): `crates/kinds/src/apps.rs`'s edit mix, each edit
// a replicated mutation that reads one field of the run's row, applies the mix's mutation to it
// and writes it back, as an application's handler is a function of its base and arguments.

/** The fields of the nested document, each a kind declared inside it. */
const NESTED = { list: "list", tree: "tree", cell: "cell", order: "order" } as const;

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
 * One edit of `kind` with the mix's four numbers; answers the row as it wrote it. `order` is the plain-value list of the run's
 * note ids (`e.list(v.id("notes"))`), which the mix does not hold: an id inserted, removed or
 * moved.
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
    if (kind === "order") {
      const pool = await ctx.db
        .query("notes")
        .withIndex("by_run", (q) => q.eq("run", run))
        .take(8);
      const order = [...(row.nested.order ?? [])];
      const op = order.length === 0 ? 0 : p0 % 3;
      if (op === 0 && pool.length > 0)
        order.splice(p2 % (order.length + 1), 0, pool[p1 % pool.length]!._id);
      else if (op === 1) order.splice(p2 % order.length, 1);
      else if (op === 2) order.splice(p3 % order.length, 0, ...order.splice(p2 % order.length, 1));
      await ctx.db.patch(row._id, { nested: { ...row.nested, order } });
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
