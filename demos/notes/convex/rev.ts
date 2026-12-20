import { revisionValidator } from "@estifanos-sh/convex-embedded/values";
import { paginationOptsValidator } from "convex/server";
import { ConvexError, type GenericId, type Infer, v } from "convex/values";

import { internal } from "./_generated/api";
import { replicated, revisions, type QueryCtx } from "./_embedded/rev";
import { member } from "./lib/access";
import { discard, restore as restored, save } from "./lib/saved";
import { savedProps, savedRich } from "./schema";

const history = revisions("pages");
const blocked = revisions("blocks");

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

/**
 * The page's newest revision across its row and its blocks' rows, null when it has none. A block
 * write the deployment refused (one a lock turned away) is kept as a `rejected` revision of the
 * block's row, never the page's, so the page reads each of its blocks' newest too: its blocks
 * through `by_page` and their newest revisions in one call, what the page's blocks touch and no
 * more.
 */
export const newest = replicated.query({
  args: { id: v.id("pages") },
  returns: v.union(revisionValidator, v.null()),
  handler: async (ctx, { id }) => {
    await reach(ctx, id, "viewer");
    const one = { cursor: null, numItems: 1 };
    let newest: Infer<typeof revisionValidator> | null =
      (await history.list(ctx, id, one)).page[0] ?? null;
    const blocks = [];
    for await (const block of ctx.db.query("blocks").withIndex("by_page", (q) => q.eq("page", id)))
      blocks.push(block._id);
    for (const held of await blocked.newest(ctx, blocks))
      if (held !== null && (newest === null || held.createdAt > newest.createdAt)) newest = held;
    return newest;
  },
});

/** A block a savepoint kept, at its depth in the page as it read then. */
const savedBlock = v.object({
  block: v.id("blocks"),
  depth: v.number(),
  key: v.string(),
  type: v.string(),
  content: savedRich,
  props: savedProps,
  table: v.optional(v.any()),
});
type Saved = Infer<typeof savedBlock>;

/**
 * The body a savepoint kept, its blocks in reading order. A private block's text and props are
 * its envelope, sealed for `blocks` and copied whole, so it opens there alone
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
        key: row.key,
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
    await ctx.scheduler.runAfter(0, internal.rev.discarded, { id, revId });
    return await history.remove(ctx, id, revId);
  },
});

/** Deletes what a removed savepoint kept, a batch a transaction (`lib/saved.ts`, `discard`). */
export const discarded = replicated.internalMutation({
  args: { id: v.id("pages"), revId: v.string() },
  returns: v.null(),
  handler: async (ctx, { id, revId }) => {
    if (!(await discard(ctx, id, revId)))
      await ctx.scheduler.runAfter(0, internal.rev.discarded, { id, revId });
    return null;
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
