import type { GenericId } from "convex/values";

import type { MutationCtx } from "../_embedded/rev";

/**
 * A savepoint's blocks and block orders, by value, under `revId`, the revision of their page it
 * was taken with. A private block's envelope is copied as it is, never opened
 * (docs/spec/fields/sealed.yaml, Blind).
 */
export async function save(ctx: MutationCtx, page: GenericId<"pages">, revId: string) {
  for await (const { _id: block, _creationTime: _, ...saved } of ctx.db
    .query("blocks")
    .withIndex("by_page", (q) => q.eq("page", page)))
    await ctx.db.insert("savedBlocks", { ...saved, revId, block });
  for await (const { _id: order, _creationTime: _, ...saved } of ctx.db
    .query("orders")
    .withIndex("by_page_and_parent", (q) => q.eq("page", page)))
    await ctx.db.insert("savedOrders", { ...saved, revId, order });
}

/**
 * Puts back every block and order `revId` saved that the page still holds and deletes each one
 * made since. A block deleted since stays deleted: its id is gone and no insert can take it.
 */
export async function restore(ctx: MutationCtx, page: GenericId<"pages">, revId: string) {
  const blocks = new Set<string>();
  for await (const { _id, _creationTime, revId: _, block, ...value } of ctx.db
    .query("savedBlocks")
    .withIndex("by_revId", (q) => q.eq("revId", revId))) {
    blocks.add(block);
    if ((await ctx.db.get(block)) !== null) await ctx.db.replace(block, value);
  }
  for await (const block of ctx.db.query("blocks").withIndex("by_page", (q) => q.eq("page", page)))
    if (!blocks.has(block._id)) await ctx.db.delete(block._id);
  const orders = new Set<string>();
  for await (const { _id, _creationTime, revId: _, order, ...value } of ctx.db
    .query("savedOrders")
    .withIndex("by_revId", (q) => q.eq("revId", revId))) {
    orders.add(order);
    if ((await ctx.db.get(order)) !== null) await ctx.db.replace(order, value);
  }
  for await (const order of ctx.db
    .query("orders")
    .withIndex("by_page_and_parent", (q) => q.eq("page", page)))
    if (!orders.has(order._id)) await ctx.db.delete(order._id);
}

/** Deletes what `save` kept of `page` under `revId`, once the revision itself is removed. */
export async function discard(ctx: MutationCtx, page: GenericId<"pages">, revId: string) {
  for await (const row of ctx.db
    .query("savedBlocks")
    .withIndex("by_revId", (q) => q.eq("revId", revId)))
    if (row.page === page) await ctx.db.delete(row._id);
  for await (const row of ctx.db
    .query("savedOrders")
    .withIndex("by_revId", (q) => q.eq("revId", revId)))
    if (row.page === page) await ctx.db.delete(row._id);
}
