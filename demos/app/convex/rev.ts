import { revisionValidator } from "@estifanos-sh/convex-embedded/server";
import { v } from "convex/values";

import { components } from "./_generated/api";
import { replicated, revisions } from "./embedded";

export const { get, list, remove } = revisions("documents");

const { rev } = components.embedded;

/** A revision as a result: its row named by the table's id, so a replay maps it as the device's. */
const revisionResult = v.object({ ...revisionValidator.fields, rowId: v.id("documents") });

/**
 * Saves a document and its blocks in one transaction: a revision of the document row, and each
 * block's values beside it, so the savepoint's rows and bytes count against Convex's limits.
 */
export const create = replicated.mutation({
  args: { id: v.id("documents") },
  returns: revisionResult,
  handler: async (ctx, { id }) => {
    const document = await ctx.db.get(id);
    if (document === null) throw new Error("Document not found.");
    const { _id, _creationTime, ...value } = document;
    const created = await ctx.runMutation(rev.create, {
      table: "documents",
      rowId: id,
      value,
      deleted: false,
    });
    const blocks = await ctx.db
      .query("blocks")
      .withIndex("by_documentId", (q) => q.eq("documentId", id))
      .collect();
    for (const { _id: block, _creationTime: _, ...saved } of blocks)
      await ctx.db.insert("savedBlocks", { ...saved, revId: created.revId, block });
    return { ...created, rowId: id };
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
