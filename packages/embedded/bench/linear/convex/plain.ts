import { makeFunctionReference, mutationGeneric } from "convex/server";
import { ConvexError, v } from "convex/values";

/** A plain Convex paper of `run`, the `inserts` check's control for `papers:create`. */
export const create = mutationGeneric({
  args: { run: v.string() },
  handler: async (ctx, { run }) => await ctx.db.insert("plainPapers", { run, blocks: [] }),
});

export const spoil = mutationGeneric({
  args: { paper: v.id("plainPapers") },
  handler: async (ctx, { paper }) => {
    await ctx.db.patch(paper, { run: "spoiled" });
    throw new Error("spoiled");
  },
});

export const write = mutationGeneric({
  args: { paper: v.id("plainPapers"), run: v.string() },
  handler: async (ctx, { paper, run }) => {
    await ctx.db.patch(paper, { run });
  },
});

/** A plain Convex write of `kinds:edit`'s shape: a read, a caught nested throw, a nested write. */
export const edit = mutationGeneric({
  args: { paper: v.id("plainPapers"), run: v.string() },
  handler: async (ctx, { paper, run }) => {
    await ctx.db.get(paper);
    try {
      await ctx.runMutation(makeFunctionReference<"mutation">("plain:spoil"), { paper });
    } catch (error) {
      if (!String(error).includes("spoiled")) throw error;
    }
    await ctx.runMutation(makeFunctionReference<"mutation">("plain:write"), { paper, run });
    return await ctx.db.get(paper);
  },
});

/** A plain Convex block after `after`, the `inserts` check's control for `papers:insert`. */
export const insert = mutationGeneric({
  args: {
    paper: v.id("plainPapers"),
    after: v.union(v.id("plainBlocks"), v.null()),
    text: v.string(),
  },
  handler: async (ctx, { paper, after, text }) => {
    const found = await ctx.db.get(paper);
    if (found === null) throw new ConvexError({ code: "NOT_FOUND", id: paper });
    const id = await ctx.db.insert("plainBlocks", { paper, text });
    const blocks = Array.isArray(found.blocks) ? [...found.blocks] : [];
    blocks.splice(after === null ? 0 : blocks.indexOf(after) + 1, 0, id);
    await ctx.db.patch(paper, { blocks });
    return id;
  },
});
