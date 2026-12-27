import { paginationOptsValidator } from "convex/server";
import { ConvexError, v } from "convex/values";

import { replicated } from "./_embedded/papers";
import { copied } from "../../../../../demos/notes/convex/lib/blocks";
import { clipped, mapped, scalarAt, typed, type Rich } from "../../../../../demos/notes/lib/rich";

// The `blocks` product check (`bench/blocks.ts`): the notes demo's block editing
// (`demos/notes/convex/blocks.ts`) on a paper of a run, each block a row, the paper's body the order
// of them, a new block's id answered to the device that made it.

/** The patch writing `content` to a block, its `text` copy and stamps with it, as the notes demo's `blocks.ts` writes them. */
const written = (
  block: { seen: { stamp?: number }; content: Rich; text: string },
  content: Rich,
) => ({
  content,
  ...copied(block, content),
});

/** A paper of `run` with an empty body. */
export const create = replicated.mutation({
  args: { run: v.string() },
  handler: async (ctx, { run }) => await ctx.db.insert("papers", { run, body: {} }),
});

/** A paper of `run` whose body lists `ids`. */
export const copy = replicated.mutation({
  args: { run: v.string(), ids: v.array(v.id("paragraphs")) },
  handler: async (ctx, { run, ids }) =>
    await ctx.db.insert("papers", { run, body: { blocks: ids } }),
});

/** A new block of `text` in the paper's body, after `after` (first when null). */
export const insert = replicated.mutation({
  args: { paper: v.id("papers"), after: v.union(v.id("paragraphs"), v.null()), text: v.string() },
  handler: async (ctx, { paper, after, text }) => {
    const found = await ctx.db.get(paper);
    if (found === null) throw new ConvexError({ code: "NOT_FOUND", id: paper });
    const id = await ctx.db.insert("paragraphs", {
      paper,
      content: { text, marks: [] },
      text,
      seen: {},
    });
    const ids = [...(found.body.blocks ?? [])];
    ids.splice(after === null ? 0 : ids.indexOf(after) + 1, 0, id);
    await ctx.db.patch(paper, { body: { blocks: ids } });
    return id;
  },
});

/** The paper's run renamed, a plain field {@link trim} decides by. */
export const rename = replicated.mutation({
  args: { paper: v.id("papers"), run: v.string() },
  handler: async (ctx, { paper, run }) => await ctx.db.patch(paper, { run }),
});

/** Drops the body's last block, or its first where the run ends `:first`: a run may decide apart from its device's. */
export const trim = replicated.mutation({
  args: { paper: v.id("papers") },
  handler: async (ctx, { paper }) => {
    const found = await ctx.db.get(paper);
    if (found === null) return null;
    const ids = [...(found.body.blocks ?? [])];
    if (found.run.endsWith(":first")) ids.shift();
    else ids.pop();
    await ctx.db.patch(paper, { body: { blocks: ids } });
    return null;
  },
});

/** A block inserted and deleted by one mutation, whose fields are collected as any deleted row's. */
export const fleeting = replicated.mutation({
  args: { paper: v.id("papers"), text: v.string() },
  handler: async (ctx, { paper, text }) => {
    const id = await ctx.db.insert("paragraphs", {
      paper,
      content: { text, marks: [] },
      text,
      seen: {},
    });
    await ctx.db.delete(id);
    return id;
  },
});

/** A keystroke: the block's input changed from `base` to `text`. */
export const type = replicated.mutation({
  args: { id: v.id("paragraphs"), text: v.string(), base: v.optional(v.string()) },
  handler: async (ctx, { id, text, base }) => {
    const block = await ctx.db.get(id);
    if (block === null) throw new ConvexError({ code: "NOT_FOUND", id });
    await ctx.db.patch(id, written(block, typed(block.content, base, text)));
    return null;
  },
});

/**
 * Enter at `at` of `base`: the block keeps the text before it, a new block after it the rest. The
 * control row `gate` of `${paper}:ctl`, which no device holds, refuses it (`refuse`) or skips it (`skip`).
 */
export const split = replicated.mutation({
  args: {
    id: v.id("paragraphs"),
    at: v.number(),
    base: v.optional(v.string()),
    gate: v.optional(v.number()),
  },
  handler: async (ctx, { id, at, base, gate }) => {
    const block = await ctx.db.get(id);
    if (block === null) throw new ConvexError({ code: "NOT_FOUND", id });
    const control =
      gate === undefined
        ? null
        : await ctx.db
            .query("watch")
            .withIndex("by_run", (q) => q.eq("run", `${block.paper}:ctl`).eq("n", gate))
            .unique();
    if (control?.body.startsWith("refuse") === true) throw new ConvexError({ code: "REFUSED", id });
    if (control?.body.startsWith("skip") === true) return null;
    if (block.stamp !== block.seen.stamp) throw new ConvexError({ code: "MOVED", id });
    const paper = await ctx.db.get(block.paper);
    if (paper === null) throw new ConvexError({ code: "NOT_FOUND", id: block.paper });
    const ids = [...(paper.body.blocks ?? [])];
    if (!ids.includes(id)) throw new ConvexError({ code: "MOVED", id });
    const { text, marks } = block.content;
    const cut = scalarAt(text, mapped(text, base, at));
    const all = Array.from(text);
    await ctx.db.patch(
      id,
      written(block, {
        text: all.slice(0, cut).join(""),
        marks: clipped(marks, 0, cut),
      }),
    );
    const created = await ctx.db.insert("paragraphs", {
      paper: block.paper,
      content: { text: all.slice(cut).join(""), marks: [] },
      text: all.slice(cut).join(""),
      seen: {},
    });
    ids.splice(ids.indexOf(id) + 1, 0, created);
    await ctx.db.patch(block.paper, { body: { blocks: ids } });
    return created;
  },
});

/**
 * Backspace at a block's start, as the notes demo's `blocks:merge`: its text and marks join the end
 * of `into`'s, and it leaves the body and the paper.
 */
export const merge = replicated.mutation({
  args: { id: v.id("paragraphs"), into: v.id("paragraphs") },
  handler: async (ctx, { id, into }) => {
    const block = await ctx.db.get(id);
    const target = await ctx.db.get(into);
    if (block === null) throw new ConvexError({ code: "NOT_FOUND", id });
    if (target === null) throw new ConvexError({ code: "NOT_FOUND", id: into });
    if (block.stamp !== block.seen.stamp) throw new ConvexError({ code: "MOVED", id });
    const paper = await ctx.db.get(block.paper);
    if (paper === null) throw new ConvexError({ code: "NOT_FOUND", id: block.paper });
    const ids = paper.body.blocks ?? [];
    if (!ids.includes(id)) throw new ConvexError({ code: "MOVED", id });
    const offset = Array.from(target.content.text).length;
    await ctx.db.patch(
      into,
      written(target, {
        text: target.content.text + block.content.text,
        marks: [
          ...target.content.marks,
          ...block.content.marks.map((mark) => ({
            ...mark,
            from: mark.from + offset,
            to: mark.to + offset,
          })),
        ],
      }),
    );
    await ctx.db.patch(block.paper, { body: { blocks: ids.filter((each) => each !== id) } });
    await ctx.db.delete(id);
    return null;
  },
});

/** A block of each text in a paper, as a note's blocks are inserted. */
export const seed = replicated.mutation({
  args: { paper: v.id("papers"), texts: v.array(v.string()) },
  handler: async (ctx, { paper, texts }) => {
    const ids = [];
    for (const text of texts)
      ids.push(
        await ctx.db.insert("paragraphs", {
          paper,
          content: { text, marks: [] },
          text,
          seen: {},
        }),
      );
    return ids;
  },
});

/** Appends `ids` to the paper's body, as inserting each after the last does. */
export const order = replicated.mutation({
  args: { paper: v.id("papers"), ids: v.array(v.id("paragraphs")) },
  handler: async (ctx, { paper, ids }) => {
    const found = await ctx.db.get(paper);
    if (found === null) throw new ConvexError({ code: "NOT_FOUND", id: paper });
    await ctx.db.patch(paper, { body: { blocks: [...(found.body.blocks ?? []), ...ids] } });
    return null;
  },
});

/** Sets the paper's body to `ids`, in their order. */
export const arrange = replicated.mutation({
  args: { paper: v.id("papers"), ids: v.array(v.id("paragraphs")) },
  handler: async (ctx, { paper, ids }) => {
    await ctx.db.patch(paper, { body: { blocks: ids } });
    return null;
  },
});

/** Bold over each block's first four scalars, as the notes demo's `blocks:edit` writes it. */
export const bold = replicated.mutation({
  args: { ids: v.array(v.id("paragraphs")) },
  handler: async (ctx, { ids }) => {
    for (const id of ids) {
      const block = await ctx.db.get(id);
      if (block === null) throw new ConvexError({ code: "NOT_FOUND", id });
      const { text } = block.content;
      await ctx.db.patch(
        id,
        written(block, { text, marks: [{ from: 0, to: 4, key: "bold", value: true }] }),
      );
    }
    return null;
  },
});

/** The paper's body order, as the notes demo's `documents:outline`. */
export const outline = replicated.query({
  args: { paper: v.id("papers") },
  handler: async (ctx, { paper }) => (await ctx.db.get(paper))?.body.blocks ?? [],
});

/** The paper itself, as a screen showing its title holds it. */
export const get = replicated.query({
  args: { paper: v.id("papers") },
  handler: async (ctx, { paper }) => await ctx.db.get(paper),
});

/** The paper's blocks a page at a time, as the notes demo's `documents:blocks`. */
export const page = replicated.query({
  args: { paper: v.id("papers"), paginationOpts: paginationOptsValidator },
  handler: async (ctx, { paper, paginationOpts }) =>
    await ctx.db
      .query("paragraphs")
      .withIndex("by_paper", (q) => q.eq("paper", paper))
      .paginate(paginationOpts),
});

/** Deletes `take` of the paper's blocks, and the paper once none is left: whether it is gone. */
export const clear = replicated.mutation({
  args: { paper: v.id("papers"), take: v.number() },
  handler: async (ctx, { paper, take }) => {
    const blocks = await ctx.db
      .query("paragraphs")
      .withIndex("by_paper", (q) => q.eq("paper", paper))
      .take(take);
    for (const block of blocks) await ctx.db.delete(block._id);
    if (blocks.length === take) return false;
    if ((await ctx.db.get(paper)) !== null) await ctx.db.delete(paper);
    return true;
  },
});

export const experimental_reuseContext = true;
