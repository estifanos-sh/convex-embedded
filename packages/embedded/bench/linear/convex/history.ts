import { componentsGeneric, type FunctionReference } from "convex/server";
import { v } from "convex/values";

import { replicated, revisions } from "./_embedded/history";

const history = revisions("notes");
const removal: FunctionReference<"mutation", "internal"> = componentsGeneric().embedded.rev.remove;
const listing: FunctionReference<"query", "internal"> = componentsGeneric().embedded.rev.list;

/**
 * A note's text, its list's items, each with the `_id` the engine gave it, and its plain text: a
 * device whose page reads every field of the note holds it whole, as a savepoint of it reads it.
 */
const shape = (
  note: { body: { text: string }; plain: string; doc: { items?: { n: number }[] } } | null,
) =>
  note === null ? null : { text: note.body.text, items: note.doc.items ?? [], plain: note.plain };

/** A savepoint of the note as it stands. */
export const save = replicated.mutation({
  args: { id: v.id("notes") },
  handler: async (ctx, { id }) => {
    const saved = await history.create(ctx, id);
    return { revId: saved.revId, ...shape(await ctx.db.get(id))! };
  },
});

/** Revision `revId` of the note removed by a call handed `bytesRead` bytes to read. */
export const remove = replicated.mutation({
  args: { id: v.id("notes"), revId: v.string(), bytesRead: v.number() },
  handler: async (ctx, { id, revId, bytesRead }) => {
    await ctx.runMutation(
      removal,
      { revId, of: { subject: "row", table: "notes", rowId: id } },
      { transactionLimits: { bytesRead } },
    );
    return null;
  },
});

/**
 * How many revisions of the note a page answers whose call is handed `short` bytes fewer than an
 * unlimited page of them read.
 */
export const handed = replicated.query({
  args: { id: v.id("notes"), short: v.number() },
  handler: async (ctx, { id, short }): Promise<number> => {
    const args = {
      where: { table: "notes", rowId: id },
      paginationOpts: { numItems: 8, cursor: null },
    };
    const read = async () => (await ctx.meta.getTransactionMetrics()).bytesRead.used;
    const before = await read();
    await ctx.runQuery(listing, args);
    const bytesRead = (await read()) - before - short;
    const listed = await ctx.runQuery(listing, args, { transactionLimits: { bytesRead } });
    return listed.page.length;
  },
});

const retention: FunctionReference<"mutation", "internal"> =
  componentsGeneric().embedded.rev.retain;

/** A revision kept of the row `id` of the device's own table `shapeLocal`, asked of the component. */
export const local = replicated.mutation({
  args: { id: v.string() },
  handler: async (ctx, { id }) => {
    await ctx.runMutation(retention, {
      table: "shapeLocal",
      rowId: id,
      value: { body: "kept" },
      deleted: false,
      origin: "savepoint",
    });
    return null;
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

/** The note's text, items and plain text. */
export const get = replicated.query({
  args: { id: v.id("notes") },
  handler: async (ctx, { id }) => shape(await ctx.db.get(id)),
});

/**
 * Every revision of the note, newest first, with the text and items each holds. It reaches the
 * note first and throws when it is absent, as an application's access check does, so a watch
 * that answers over a state without the note answers an error.
 */
export const list = replicated.query({
  args: { id: v.id("notes") },
  handler: async (ctx, { id }) => {
    if ((await ctx.db.get(id)) === null) throw new Error(`note ${id} not found`);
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
          items: revision.value?.doc.items ?? null,
        });
      cursor = listed.continueCursor;
      done = listed.isDone;
    }
    return held;
  },
});

/** The note's newest `numItems` revisions, one page of `history.list` as it hands them. */
export const page = replicated.query({
  args: { id: v.id("notes"), numItems: v.number() },
  handler: async (ctx, { id, numItems }) =>
    (await history.list(ctx, id, { numItems, cursor: null })).page,
});

/**
 * Every revision of the note, newest first, each whole as `history.list` hands it. It reaches the
 * note first, as an application's access check reads the row whose revisions it lists without
 * returning it (the notes demo's `rev:list` reads the page and its member). `annotated` adds an
 * `_id` of the handler's own beside each.
 */
export const whole = replicated.query({
  args: { id: v.id("notes"), annotated: v.optional(v.literal(true)) },
  handler: async (ctx, { id, annotated }) => {
    if ((await ctx.db.get(id)) === null) throw new Error(`note ${id} not found`);
    const held = [];
    for (let cursor: string | null = null, done = false; !done;) {
      const listed = await history.list(ctx, id, { numItems: 256, cursor });
      for (const revision of listed.page)
        held.push(annotated ? { ...revision, _id: "annotation" } : revision);
      cursor = listed.continueCursor;
      done = listed.isDone;
    }
    return held;
  },
});

export const experimental_reuseContext = true;
