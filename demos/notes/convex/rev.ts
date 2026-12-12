import { revisionValidator } from "@estifanos-sh/convex-embedded/values";
import { paginationOptsValidator } from "convex/server";
import { ConvexError, type GenericId, type Infer, v } from "convex/values";

import { replicated, revisions, type QueryCtx } from "./_embedded/rev";
import { member } from "./lib/access";
import { discard, restore as restored, save } from "./lib/saved";
import { richValidator } from "./schema";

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

/** A block a savepoint kept, at its depth in the page as it read then. */
const savedBlock = v.object({
  block: v.id("blocks"),
  depth: v.number(),
  type: v.string(),
  content: richValidator,
  props: v.record(v.string(), v.any()),
  table: v.optional(v.any()),
});
type Saved = Infer<typeof savedBlock>;

/**
 * The body a savepoint kept, its blocks in reading order. A private block's text and props are
 * absent: its envelope was sealed for `blocks` and copied whole, so it opens there alone
 * (docs/spec/fields/sealed.yaml, Bound).
 */
export const blocks = replicated.query({
  args: { id: v.id("pages"), revId: v.string() },
  returns: v.array(savedBlock),
  handler: async (ctx, { id, revId }) => {
    await reach(ctx, id, "viewer");
    const kept = new Map<GenericId<"blocks">, Omit<Saved, "block" | "depth">>();
    for await (const row of ctx.db
      .query("savedBlocks")
      .withIndex("by_page_and_revId", (q) => q.eq("page", id).eq("revId", revId)))
      kept.set(row.block, {
        type: row.type,
        content: row.content,
        props: row.props,
        ...(row.table === undefined ? {} : { table: row.table }),
      });
    const orders = new Map<GenericId<"blocks"> | null, GenericId<"blocks">[]>();
    for await (const row of ctx.db
      .query("savedOrders")
      .withIndex("by_page_and_revId", (q) => q.eq("page", id).eq("revId", revId)))
      orders.set(row.parent ?? null, row.blocks);
    const read: Saved[] = [];
    const walk = (parent: GenericId<"blocks"> | null, depth: number): void => {
      for (const block of orders.get(parent) ?? []) {
        const value = kept.get(block);
        if (value === undefined) continue;
        read.push({ block, depth, ...value });
        walk(block, depth + 1);
      }
    };
    walk(null, 0);
    return read;
  },
});

export const remove = replicated.mutation({
  args: { id: v.id("pages"), revId: v.string() },
  returns: v.null(),
  handler: async (ctx, { id, revId }) => {
    await reach(ctx, id, "editor");
    await discard(ctx, id, revId);
    return await history.remove(ctx, id, revId);
  },
});

/**
 * Saves a page and its blocks in one transaction: a revision of the page row, and each block's
 * values and order beside it, so the savepoint's rows and bytes count against Convex's limits.
 */
export const create = replicated.mutation({
  args: { id: v.id("pages") },
  returns: revisionResult,
  handler: async (ctx, { id }) => {
    await reach(ctx, id, "editor");
    const created = await history.create(ctx, id);
    await save(ctx, id, created.revId);
    return created;
  },
});

/**
 * Restores a revision of a page. A savepoint puts back every block and order it saved, one deleted
 * since under a new id, and deletes each one added since; a refused write is written again by value.
 */
export const restore = replicated.mutation({
  args: { id: v.id("pages"), revId: v.string() },
  returns: revisionResult,
  handler: async (ctx, { id, revId }) => {
    await reach(ctx, id, "editor");
    const revision = await history.restore(ctx, id, revId);
    if (revision.deleted || revision.origin !== "savepoint") return revision;
    await restored(ctx, id, revId);
    return revision;
  },
});
