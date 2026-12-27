import { paginationOptsValidator } from "convex/server";
import { v } from "convex/values";

import { replicated } from "./_embedded/structured";

// The `plain`, `structured` and `refile` product checks (`bench/plain.ts`, `bench/structured.ts`,
// `bench/refile.ts`): every write names the run's one sheet and its blocks by position, so a device
// and the deployment run the same write whatever ids each holds.

const clamp = (at: number, length: number): number => Math.max(0, Math.min(at, length));

const spliced = (text: string, at: number, insert: string): string => {
  const scalars = Array.from(text);
  scalars.splice(clamp(at, scalars.length), 0, ...Array.from(insert));
  return scalars.join("");
};

export const create = replicated.mutation({
  args: { run: v.string(), name: v.string() },
  handler: async (ctx, { run, name }) => {
    await ctx.db.insert("sheets", { run, name, title: "", body: {} });
    return null;
  },
});

/** Writes the sheet's plain name, and nothing else of it. */
export const rename = replicated.mutation({
  args: { run: v.string(), name: v.string() },
  handler: async (ctx, { run, name }) => {
    const sheet = await ctx.db
      .query("sheets")
      .withIndex("by_run", (q) => q.eq("run", run))
      .first();
    if (sheet === null) throw new Error(`no sheet for ${run}`);
    await ctx.db.patch(sheet._id, { name });
    return null;
  },
});

/** Inserts `text` into the sheet's collaborative title at `at`, and writes nothing else of it. */
export const retitle = replicated.mutation({
  args: { run: v.string(), at: v.number(), text: v.string() },
  handler: async (ctx, { run, at, text }) => {
    const sheet = await ctx.db
      .query("sheets")
      .withIndex("by_run", (q) => q.eq("run", run))
      .first();
    if (sheet === null) throw new Error(`no sheet for ${run}`);
    await ctx.db.patch(sheet._id, { title: spliced(sheet.title, at, text) });
    return null;
  },
});

/** A new block holding `content`, placed at `at` in the sheet's body. */
export const add = replicated.mutation({
  args: { run: v.string(), at: v.number(), content: v.string() },
  handler: async (ctx, { run, at, content }) => {
    const sheet = await ctx.db
      .query("sheets")
      .withIndex("by_run", (q) => q.eq("run", run))
      .first();
    if (sheet === null) throw new Error(`no sheet for ${run}`);
    const block = await ctx.db.insert("blocks", { run, sheet: sheet._id, content });
    const blocks = [...(sheet.body.blocks ?? [])];
    blocks.splice(clamp(at, blocks.length), 0, block);
    await ctx.db.patch(sheet._id, { body: { blocks } });
    return null;
  },
});

/** A new block of the sheet, read back in the handler that inserted it, as Convex returns it. */
export const place = replicated.mutation({
  args: { run: v.string(), content: v.string() },
  handler: async (ctx, { run, content }) => {
    const sheet = await ctx.db
      .query("sheets")
      .withIndex("by_run", (q) => q.eq("run", run))
      .first();
    if (sheet === null) throw new Error(`no sheet for ${run}`);
    const block = await ctx.db.insert("blocks", { run, sheet: sheet._id, content });
    const placed = await ctx.db.get(block);
    if (placed === null) throw new Error(`the block ${block} was not read back`);
    return block;
  },
});

/** Appends `text` to the content of the sheet's first block by its index, the body unread. */
export const append = replicated.mutation({
  args: { run: v.string(), text: v.string() },
  handler: async (ctx, { run, text }) => {
    const sheet = await ctx.db
      .query("sheets")
      .withIndex("by_run", (q) => q.eq("run", run))
      .first();
    if (sheet === null) throw new Error(`no sheet for ${run}`);
    const block = await ctx.db
      .query("blocks")
      .withIndex("by_sheet", (q) => q.eq("sheet", sheet._id))
      .first();
    if (block === null) throw new Error(`no block for ${run}`);
    await ctx.db.patch(block._id, { content: `${block.content}${text}` });
    return null;
  },
});

/** The block `id` names, or null. */
export const block = replicated.query({
  args: { id: v.id("blocks") },
  handler: async (ctx, { id }) => await ctx.db.get(id),
});

/** Moves the block at `from` to `to` in the sheet's body. */
export const move = replicated.mutation({
  args: { run: v.string(), from: v.number(), to: v.number() },
  handler: async (ctx, { run, from, to }) => {
    const sheet = await ctx.db
      .query("sheets")
      .withIndex("by_run", (q) => q.eq("run", run))
      .first();
    if (sheet === null) throw new Error(`no sheet for ${run}`);
    const blocks = [...(sheet.body.blocks ?? [])];
    if (blocks.length === 0) return null;
    const [moved] = blocks.splice(from % blocks.length, 1);
    if (moved === undefined) return null;
    blocks.splice(clamp(to, blocks.length), 0, moved);
    await ctx.db.patch(sheet._id, { body: { blocks } });
    return null;
  },
});

/** Inserts `text` into the content of the block at `index`, when it is still a row. */
export const type = replicated.mutation({
  args: { run: v.string(), index: v.number(), at: v.number(), text: v.string() },
  handler: async (ctx, { run, index, at, text }) => {
    const sheet = await ctx.db
      .query("sheets")
      .withIndex("by_run", (q) => q.eq("run", run))
      .first();
    if (sheet === null) throw new Error(`no sheet for ${run}`);
    const blocks = sheet.body.blocks ?? [];
    const id = blocks[index % Math.max(1, blocks.length)];
    if (id === undefined) return null;
    const block = await ctx.db.get(id);
    if (block === null) return null;
    await ctx.db.patch(block._id, { content: spliced(block.content, at, text) });
    return null;
  },
});

/** Deletes the block at `index`, its row and its place in the body. */
export const remove = replicated.mutation({
  args: { run: v.string(), index: v.number() },
  handler: async (ctx, { run, index }) => {
    const sheet = await ctx.db
      .query("sheets")
      .withIndex("by_run", (q) => q.eq("run", run))
      .first();
    if (sheet === null) throw new Error(`no sheet for ${run}`);
    const blocks = [...(sheet.body.blocks ?? [])];
    if (blocks.length === 0) return null;
    const [removed] = blocks.splice(index % blocks.length, 1);
    if (removed === undefined) return null;
    if ((await ctx.db.get(removed)) !== null) await ctx.db.delete(removed);
    await ctx.db.patch(sheet._id, { body: { blocks } });
    return null;
  },
});

/**
 * The run's sheet as a replica holds it, its ids aside: its name, its title, and each block of
 * its body in order, `null` for an id whose row is gone.
 */
export const snapshot = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const sheet = await ctx.db
      .query("sheets")
      .withIndex("by_run", (q) => q.eq("run", run))
      .first();
    if (sheet === null) return null;
    const blocks = await Promise.all(
      (sheet.body.blocks ?? []).map(async (id) => (await ctx.db.get(id))?.content ?? null),
    );
    return { name: sheet.name, title: sheet.title, blocks };
  },
});

/** The run's sheet and its blocks whole, what a device stores and its mutations read. */
export const held = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const sheet = await ctx.db
      .query("sheets")
      .withIndex("by_run", (q) => q.eq("run", run))
      .first();
    if (sheet === null) return null;
    const blocks = await ctx.db
      .query("blocks")
      .withIndex("by_sheet", (q) => q.eq("sheet", sheet._id))
      .collect();
    return { sheet, blocks };
  },
});

/** The ids of the sheet's blocks in order, its row read by id, as the notes demo's `outline`. */
export const outline = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const found = await ctx.db
      .query("sheets")
      .withIndex("by_run", (q) => q.eq("run", run))
      .first();
    if (found === null) return [];
    const sheet = await ctx.db.get(found._id);
    return sheet?.body.blocks ?? [];
  },
});

/** A page of the sheet's blocks, its rows read by its index, as the notes demo's `blocks`. */
export const page = replicated.query({
  args: { run: v.string(), paginationOpts: paginationOptsValidator },
  handler: async (ctx, { run, paginationOpts }) => {
    const sheet = await ctx.db
      .query("sheets")
      .withIndex("by_run", (q) => q.eq("run", run))
      .first();
    if (sheet === null) return { page: [], isDone: true, continueCursor: "" };
    return await ctx.db
      .query("blocks")
      .withIndex("by_sheet", (q) => q.eq("sheet", sheet._id))
      .paginate(paginationOpts);
  },
});

/** The run's sheets' names and titles, as a list of documents shows them. */
export const listing = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const sheets = await ctx.db
      .query("sheets")
      .withIndex("by_run", (q) => q.eq("run", run))
      .take(32);
    return sheets.map(({ name, title }) => ({ name, title }));
  },
});

export const experimental_reuseContext = true;
