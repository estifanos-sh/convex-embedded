import type { GenericId } from "convex/values";

import type { MutationCtx } from "../_embedded/rev";

/**
 * A savepoint's blocks and block orders, by value, under `revId`, the revision of their page it
 * was taken with. A private block's envelopes are copied as they are, never opened
 * (docs/spec/fields/sealed.yaml, Blind), and restored to the block they were sealed for (Bound).
 */
export async function save(ctx: MutationCtx, page: GenericId<"pages">, revId: string) {
  // Who wrote a block last stays the live block's: a savepoint keeps its value alone.
  for await (const {
    _id: block,
    _creationTime: _,
    editedAt: _at,
    editedBy: _by,
    ...saved
  } of ctx.db.query("blocks").withIndex("by_page", (q) => q.eq("page", page)))
    await ctx.db.insert("savedBlocks", { ...saved, revId, block });
  for await (const { _id: order, _creationTime: _, ...saved } of ctx.db
    .query("orders")
    .withIndex("by_page_and_parent", (q) => q.eq("page", page)))
    await ctx.db.insert("savedOrders", { ...saved, revId, order });
}

/**
 * Returns the page to what `revId` saved, as a version restore does: every block and order it saved
 * is put back and each one made since is deleted. One deleted since comes back under a new id, since
 * no insert can take a deleted one, and the orders, parents and comments that named it name the new.
 */
export async function restore(ctx: MutationCtx, page: GenericId<"pages">, revId: string) {
  const saved = [];
  for await (const row of ctx.db
    .query("savedBlocks")
    .withIndex("by_page_and_revId", (q) => q.eq("page", page).eq("revId", revId)))
    saved.push(row);
  const ids = new Map<GenericId<"blocks">, GenericId<"blocks">>();
  for (const { _id, _creationTime, revId: _, block, ...value } of saved)
    if ((await ctx.db.get(block)) === null) ids.set(block, await ctx.db.insert("blocks", value));
  const id = (block: GenericId<"blocks">) => ids.get(block) ?? block;
  const blocks = new Set<string>();
  for (const { _id, _creationTime, revId: _, block, parent, ...value } of saved) {
    blocks.add(id(block));
    await ctx.db.replace(
      id(block),
      parent === undefined ? value : { ...value, parent: id(parent) },
    );
  }
  for await (const block of ctx.db.query("blocks").withIndex("by_page", (q) => q.eq("page", page)))
    if (!blocks.has(block._id)) await ctx.db.delete(block._id);
  const orders = new Set<string>();
  for await (const { _id, _creationTime, revId: _, order, parent, above, ...value } of ctx.db
    .query("savedOrders")
    .withIndex("by_page_and_revId", (q) => q.eq("page", page).eq("revId", revId))) {
    const row = {
      ...value,
      ...(parent === undefined ? {} : { parent: id(parent) }),
      ...(above === undefined ? {} : { above: id(above) }),
      blocks: value.blocks.map(id),
    };
    if ((await ctx.db.get(order)) === null) orders.add(await ctx.db.insert("orders", row));
    else {
      await ctx.db.replace(order, row);
      orders.add(order);
    }
  }
  for await (const order of ctx.db
    .query("orders")
    .withIndex("by_page_and_parent", (q) => q.eq("page", page)))
    if (!orders.has(order._id)) await ctx.db.delete(order._id);
  if (ids.size === 0) return;
  for await (const comment of ctx.db
    .query("comments")
    .withIndex("by_page", (q) => q.eq("page", page))) {
    const block = comment.block === undefined ? undefined : ids.get(comment.block);
    if (block !== undefined) await ctx.db.patch(comment._id, { block });
  }
}

/** Deletes what `save` kept of `page` under `revId`, once the revision itself is removed. */
export async function discard(ctx: MutationCtx, page: GenericId<"pages">, revId: string) {
  for await (const row of ctx.db
    .query("savedBlocks")
    .withIndex("by_page_and_revId", (q) => q.eq("page", page).eq("revId", revId)))
    await ctx.db.delete(row._id);
  for await (const row of ctx.db
    .query("savedOrders")
    .withIndex("by_page_and_revId", (q) => q.eq("page", page).eq("revId", revId)))
    await ctx.db.delete(row._id);
}
