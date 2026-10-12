import { paginationOptsValidator } from "convex/server";
import { v } from "convex/values";

import { replicated } from "./embedded";

/** A note with an empty rich text and an empty list, which the field workloads then grow. */
export const create = replicated.mutation({
  args: {},
  handler: (ctx) => ctx.db.insert("notes", { body: { text: "", marks: [] }, doc: {} }),
});

/** One keystroke: `text` typed at the end of the note's rich text. */
export const type = replicated.mutation({
  args: { id: v.id("notes"), text: v.string() },
  handler: async (ctx, { id, text }) => {
    const note = await ctx.db.get(id);
    if (note === null) throw new Error(`note ${id} not found`);
    await ctx.db.patch(id, { body: { text: note.body.text + text, marks: note.body.marks } });
    return null;
  },
});

/** One keystroke anywhere: `remove` scalars at `pos` replaced by `text` in the note's rich text. */
export const edit = replicated.mutation({
  args: { id: v.id("notes"), pos: v.number(), remove: v.number(), text: v.string() },
  handler: async (ctx, { id, pos, remove, text }) => {
    const note = await ctx.db.get(id);
    if (note === null) throw new Error(`note ${id} not found`);
    const chars = Array.from(note.body.text);
    chars.splice(Math.min(pos, chars.length), remove, ...Array.from(text));
    await ctx.db.patch(id, { body: { text: chars.join(""), marks: note.body.marks } });
    return null;
  },
});

/** The note's text. */
export const text = replicated.query({
  args: { id: v.id("notes") },
  handler: async (ctx, { id }) => (await ctx.db.get(id))?.body.text ?? null,
});

/** One item appended to the note's list. */
export const append = replicated.mutation({
  args: { id: v.id("notes"), n: v.number() },
  handler: async (ctx, { id, n }) => {
    const note = await ctx.db.get(id);
    if (note === null) throw new Error(`note ${id} not found`);
    await ctx.db.patch(id, { doc: { items: [...(note.doc.items ?? []), { n }] } });
    return null;
  },
});

/** `count` empty notes under `run`, the notes one replication workload works on. */
export const seed = replicated.mutation({
  args: { run: v.string(), count: v.number() },
  handler: async (ctx, { run, count }) => {
    const ids = [];
    for (let at = 0; at < count; at += 1) {
      ids.push(await ctx.db.insert("notes", { body: { text: "", marks: [] }, doc: {}, run }));
    }
    return ids;
  },
});

/** The notes of `run`, each with the length of its text, a page at a time. */
export const list = replicated.query({
  args: { run: v.string(), paginationOpts: paginationOptsValidator },
  handler: async (ctx, { run, paginationOpts }) => {
    const result = await ctx.db
      .query("notes")
      .withIndex("by_run", (q) => q.eq("run", run))
      .paginate(paginationOpts);
    return {
      ...result,
      page: result.page.map((note) => ({ _id: note._id, length: note.body.text.length })),
    };
  },
});

/** The ids of the notes of `run`, a page at a time: a list that reads no collaborative field. */
export const ids = replicated.query({
  args: { run: v.string(), paginationOpts: paginationOptsValidator },
  handler: async (ctx, { run, paginationOpts }) => {
    const result = await ctx.db
      .query("notes")
      .withIndex("by_run", (q) => q.eq("run", run))
      .paginate(paginationOpts);
    return { ...result, page: result.page.map((note) => note._id) };
  },
});

/**
 * `text` typed at the end of each of `ids`, one keystroke each, in one mutation: a caller passes
 * as many as one transaction's index ranges cover.
 */
export const typeAll = replicated.mutation({
  args: { ids: v.array(v.id("notes")), text: v.string() },
  handler: async (ctx, { ids, text }) => {
    for (const id of ids) {
      const note = await ctx.db.get(id);
      if (note === null) throw new Error(`note ${id} not found`);
      await ctx.db.patch(id, { body: { text: note.body.text + text, marks: note.body.marks } });
    }
    return null;
  },
});

/** The note `id` deleted, as a second client removes what a device is still typing into. */
export const remove = replicated.mutation({
  args: { id: v.id("notes") },
  handler: async (ctx, { id }) => {
    await ctx.db.delete(id);
    return null;
  },
});
