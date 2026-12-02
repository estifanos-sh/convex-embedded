import { revisionValidator } from "@estifanos-sh/convex-embedded/values";
import { paginationOptsValidator } from "convex/server";
import { ConvexError, type GenericId, v } from "convex/values";

import { replicated, revisions, type QueryCtx } from "./_embedded/rev";
import { member } from "./lib/access";

const history = revisions("pages");

/** A revision as a result: its row named by the table's id, so a replay maps it as the device's. */
const revisionResult = v.object({ ...revisionValidator.fields, rowId: v.id("pages") });

/** The page's space, once the caller holds `role` in it. */
async function reach(ctx: QueryCtx, id: GenericId<"pages">, role: "viewer" | "editor") {
  const page = await ctx.db.get(id);
  if (page === null) throw new ConvexError({ code: "NOT_FOUND", id });
  await member(ctx, page.space, role);
  return page.space;
}

export const get = replicated.query({
  args: { id: v.id("pages"), revId: v.string() },
  returns: v.union(revisionResult, v.null()),
  handler: async (ctx, { id, revId }) => {
    await reach(ctx, id, "viewer");
    return await history.get(ctx, id, revId);
  },
});

/** A page's revisions, newest first: its savepoints, and every write of it that was refused. */
export const list = replicated.query({
  args: { id: v.id("pages"), paginationOpts: paginationOptsValidator },
  handler: async (ctx, { id, paginationOpts }) => {
    await reach(ctx, id, "viewer");
    return await history.list(ctx, id, paginationOpts);
  },
});

export const remove = replicated.mutation({
  args: { id: v.id("pages"), revId: v.string() },
  returns: v.null(),
  handler: async (ctx, { id, revId }) => {
    await reach(ctx, id, "editor");
    return await history.remove(ctx, id, revId);
  },
});

/**
 * Saves a page and its blocks in one transaction: a revision of the page row, and each block's
 * values beside it, so the savepoint's rows and bytes count against Convex's limits. A private
 * block's envelope is copied as it is, never opened (docs/spec/fields/sealed.yaml, Blind).
 */
export const create = replicated.mutation({
  args: { id: v.id("pages") },
  returns: revisionResult,
  handler: async (ctx, { id }) => {
    await reach(ctx, id, "editor");
    const created = await history.create(ctx, id);
    for await (const { _id: block, _creationTime: _, ...saved } of ctx.db
      .query("blocks")
      .withIndex("by_page", (q) => q.eq("page", id)))
      await ctx.db.insert("savedBlocks", { ...saved, revId: created.revId, block });
    return created;
  },
});

/**
 * Restores a revision of a page. A savepoint puts back every block it saved that the page still
 * holds and deletes each block added since; a refused write is written again by value.
 */
export const restore = replicated.mutation({
  args: { id: v.id("pages"), revId: v.string() },
  returns: revisionResult,
  handler: async (ctx, { id, revId }) => {
    await reach(ctx, id, "editor");
    const revision = await history.restore(ctx, id, revId);
    if (revision.deleted || revision.origin !== "savepoint") return revision;
    const kept = new Set<string>();
    for await (const { _id, _creationTime, revId: _, block, ...value } of ctx.db
      .query("savedBlocks")
      .withIndex("by_revId", (q) => q.eq("revId", revId))) {
      kept.add(block);
      // A block deleted since stays deleted: its id is gone and no insert can take it.
      if ((await ctx.db.get(block)) !== null) await ctx.db.replace(block, value);
    }
    for await (const block of ctx.db.query("blocks").withIndex("by_page", (q) => q.eq("page", id)))
      if (!kept.has(block._id)) await ctx.db.delete(block._id);
    return revision;
  },
});
