import { v } from "convex/values";

import { replicated, revisions } from "./embedded";

const history = revisions("notes");

/** A note's text and its list's items, each with the `_id` the engine gave it. */
const shape = (note: { body: { text: string }; doc: { items?: { n: number }[] } } | null) =>
  note === null ? null : { text: note.body.text, items: note.doc.items ?? [] };

/** A savepoint of the note as it stands. */
export const save = replicated.mutation({
  args: { id: v.id("notes") },
  handler: async (ctx, { id }) => {
    const saved = await history.create(ctx, id);
    return { revId: saved.revId, ...shape(await ctx.db.get(id))! };
  },
});

/** The note written back to revision `revId`; answers the note as the restore left it. */
export const restore = replicated.mutation({
  args: { id: v.id("notes"), revId: v.string() },
  handler: async (ctx, { id, revId }) => {
    await history.restore(ctx, id, revId);
    return shape(await ctx.db.get(id));
  },
});

/** The note's list without its item at `at`. */
export const drop = replicated.mutation({
  args: { id: v.id("notes"), at: v.number() },
  handler: async (ctx, { id, at }) => {
    const note = await ctx.db.get(id);
    if (note === null) throw new Error(`note ${id} not found`);
    const items = [...(note.doc.items ?? [])];
    items.splice(at, 1);
    await ctx.db.patch(id, { doc: { items } });
    return null;
  },
});

/** The note's text and items. */
export const get = replicated.query({
  args: { id: v.id("notes") },
  handler: async (ctx, { id }) => shape(await ctx.db.get(id)),
});

/** Every revision of the note, newest first, with the text and items each holds. */
export const list = replicated.query({
  args: { id: v.id("notes") },
  handler: async (ctx, { id }) => {
    const held = [];
    for (let cursor: string | null = null, done = false; !done;) {
      const listed = await history.list(ctx, id, { numItems: 256, cursor });
      for (const revision of listed.page)
        held.push({
          revId: revision.revId,
          origin: revision.origin,
          status: revision.status,
          deleted: revision.deleted,
          text: revision.value?.body.text ?? null,
          // A refused write's revision holds the collaborative fields the write changed alone.
          items:
            revision.value !== undefined && "doc" in revision.value
              ? (revision.value.doc.items ?? null)
              : null,
        });
      cursor = listed.continueCursor;
      done = listed.isDone;
    }
    return held;
  },
});

// Convex keeps this module's evaluated context for the next call it serves, so a warm call
// evaluates no module (the embedded server and its engine); the module keeps no state.
export const experimental_reuseContext = true;
