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
