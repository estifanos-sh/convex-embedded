// The engine bench's functions (`bench:page` is the gate's smoke query, `crates/bench-gate/src/gate.rs`): the engines spike's micro
// operations and the bench's notes and cards handlers (`packages/embedded/bench/linear/convex`),
// a keystroke, a list append and a page of cards, as plain Convex functions.
import { mutationGeneric, queryGeneric } from "convex/server";
import { v } from "convex/values";

export const empty = queryGeneric({ args: {}, handler: async () => null });

export const read = queryGeneric({
  args: { id: v.string() },
  handler: async (ctx, { id }) => {
    await ctx.db.get(id as never);
    return null;
  },
});

const values = new Map<number, unknown>();
const fixture = (bytes: number): unknown => {
  if (bytes === 0) return {};
  if (bytes <= 200)
    return {
      title: "a hundred bytes of row",
      n: 42,
      done: false,
      tags: ["alpha", "beta"],
      score: 0.5,
    };
  const items: unknown[] = [];
  let size = 12;
  for (let n = 0; size < bytes; n += 1) {
    items.push({ n, s: "abcdefghijklmnopqrstuvwxyzabcdefgh" });
    size += 20 + 34 + String(n).length;
  }
  return { items };
};

export const write = mutationGeneric({
  args: { id: v.string(), size: v.number() },
  handler: async (ctx, { id, size }) => {
    let value = values.get(size);
    if (value === undefined) values.set(size, (value = fixture(size)));
    await ctx.db.patch(id as never, { v: value });
    return null;
  },
});

export const awaits = queryGeneric({
  args: { n: v.number() },
  handler: async (_ctx, { n }) => {
    for (let i = 0; i < n; i += 1) await i;
    return null;
  },
});

export const reads = queryGeneric({
  args: { id: v.string(), n: v.number() },
  handler: async (ctx, { id, n }) => {
    for (let i = 0; i < n; i += 1) await ctx.db.get(id as never);
    return null;
  },
});

export const create = mutationGeneric({
  args: {},
  handler: async (ctx) =>
    await ctx.db.insert("notes", { body: { text: "", marks: [] }, plain: "", doc: {} }),
});

export const type = mutationGeneric({
  args: { id: v.string(), text: v.string() },
  handler: async (ctx, { id, text }) => {
    const note = await ctx.db.get(id as never);
    if (note === null) throw new Error(`note ${id} not found`);
    await ctx.db.patch(id as never, {
      body: { text: note.body.text + text, marks: note.body.marks },
    });
    return null;
  },
});

export const append = mutationGeneric({
  args: { id: v.string(), n: v.number() },
  handler: async (ctx, { id, n }) => {
    const note = await ctx.db.get(id as never);
    if (note === null) throw new Error(`note ${id} not found`);
    await ctx.db.patch(id as never, { doc: { items: [...(note.doc.items ?? []), { n }] } });
    return null;
  },
});

export const seed = mutationGeneric({
  args: { n: v.number(), note: v.optional(v.string()) },
  handler: async (ctx, { n, note }) => {
    await ctx.db.insert("cards", note === undefined ? { n } : { n, note });
    return null;
  },
});

export const page = queryGeneric({
  args: { limit: v.number() },
  handler: async (ctx, { limit }) =>
    (await ctx.db.query("cards").withIndex("by_n").take(limit)).map(({ n, note }) => ({
      n,
      note: note ?? null,
    })),
});
