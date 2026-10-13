import { revisionValidator } from "@estifanos-sh/convex-embedded/server";
import { paginationOptsValidator } from "convex/server";
import { v } from "convex/values";

import { components } from "./_generated/api";
import { replicated, revisions } from "./embedded";

const history = revisions("documents");
const { rev } = components.embedded;

/** A revision as a result: its row named by the table's id, so a replay maps it as the device's. */
const revisionResult = v.object({ ...revisionValidator.fields, rowId: v.id("documents") });

// The demo's access rule: every document is shared, so a caller may reach the revisions of any
// document that exists. An application with owners checks them where each handler checks this.
export const get = replicated.query({
  args: { id: v.id("documents"), revId: v.string() },
  returns: v.union(revisionResult, v.null()),
  handler: async (ctx, { id, revId }) => {
    if ((await ctx.db.get(id)) === null) throw new Error("Document not found.");
    return await history.get(ctx, id, revId);
  },
});

export const list = replicated.query({
  args: { id: v.id("documents"), paginationOpts: paginationOptsValidator },
  handler: async (ctx, { id, paginationOpts }) => {
    if ((await ctx.db.get(id)) === null) throw new Error("Document not found.");
    return await history.list(ctx, id, paginationOpts);
  },
});

export const remove = replicated.mutation({
  args: { id: v.id("documents"), revId: v.string() },
  returns: v.null(),
  handler: async (ctx, { id, revId }) => {
    if ((await ctx.db.get(id)) === null) throw new Error("Document not found.");
    return await history.remove(ctx, id, revId);
  },
});

/**
 * Saves a document and its blocks in one transaction: a revision of the document row, and each
 * block's values beside it, so the savepoint's rows and bytes count against Convex's limits.
 */
export const create = replicated.mutation({
  args: { id: v.id("documents") },
  returns: revisionResult,
  handler: async (ctx, { id }) => {
    if ((await ctx.db.get(id)) === null) throw new Error("Document not found.");
    const created = await history.create(ctx, id);
    const blocks = await ctx.db
      .query("blocks")
      .withIndex("by_documentId", (q) => q.eq("documentId", id))
      .collect();
    for (const { _id: block, _creationTime: _, ...saved } of blocks)
      await ctx.db.insert("savedBlocks", { ...saved, revId: created.revId, block });
    return created;
  },
});

/**
 * Restores a revision of a document. A savepoint puts back every block it saved that the document
 * still holds and deletes each block added since; a refused write is written again by value.
 */
export const restore = replicated.mutation({
  args: { id: v.id("documents"), revId: v.string() },
  returns: revisionResult,
  handler: async (ctx, { id, revId }) => {
    if ((await ctx.db.get(id)) === null) throw new Error("Document not found.");
    const revision = await ctx.runMutation(rev.restore, { table: "documents", rowId: id, revId });
    if (revision.deleted) {
      await ctx.db.delete(id);
      return { ...revision, rowId: id };
    }
    if (revision.origin !== "savepoint") {
      // A refused write holds the values it wrote, its collaborative ones among them only where it
      // wrote them: it is written again as a patch, which leaves every field it did not write.
      await ctx.db.patch(id, revision.value);
      return { ...revision, rowId: id };
    }
    await ctx.db.replace(id, revision.value);
    const saved = await ctx.db
      .query("savedBlocks")
      .withIndex("by_revId", (q) => q.eq("revId", revId))
      .collect();
    const kept = new Set<string>();
    for (const { _id, _creationTime, revId: _, block, ...value } of saved) {
      kept.add(block);
      // A block deleted since stays deleted: its id is gone and no insert can take it.
      if ((await ctx.db.get(block)) !== null) await ctx.db.replace(block, value);
    }
    const blocks = await ctx.db
      .query("blocks")
      .withIndex("by_documentId", (q) => q.eq("documentId", id))
      .collect();
    for (const block of blocks) if (!kept.has(block._id)) await ctx.db.delete(block._id);
    return { ...revision, rowId: id };
  },
});

// Convex keeps this module's evaluated context for the next call it serves, so a warm call
// evaluates no module; the module keeps no state.
export const experimental_reuseContext = true;
