import type { Doc, Id, MutationCtx, QueryCtx } from "./server";

/**
 * Each page's dirty flag, a small row of its own beside the page, so a write that reaches a page
 * marks it without reading the page's members, and the inbox reads only flags.
 */
export class Flags<Ctx extends QueryCtx = QueryCtx> {
  constructor(private readonly ctx: Ctx) {}

  async read(pageId: Id<"pages">): Promise<Doc<"flags"> | null> {
    return await this.ctx.db
      .query("flags")
      .withIndex("by_pageid", (q) => q.eq("pageId", pageId))
      .unique();
  }

  /** Sets the page's flag to `dirty`, creating it with the page's scope when it has none. */
  async write(
    this: Flags<MutationCtx>,
    page: Pick<Doc<"pages">, "_id" | "identity" | "replicaId" | "epoch">,
    dirty: boolean,
  ): Promise<void> {
    const flag = await this.read(page._id);
    if (flag === null) {
      const { identity, replicaId, epoch } = page;
      await this.ctx.db.insert("flags", {
        pageId: page._id,
        ...(identity === undefined ? {} : { identity }),
        replicaId,
        epoch,
        dirty,
      });
    } else if (flag.dirty !== dirty) await this.ctx.db.patch("flags", flag._id, { dirty });
  }

  /** Marks a page dirty; a page with no flag is gone. */
  async mark(this: Flags<MutationCtx>, pageId: Id<"pages">): Promise<void> {
    const flag = await this.read(pageId);
    if (flag !== null && !flag.dirty) await this.ctx.db.patch("flags", flag._id, { dirty: true });
  }

  async delete(this: Flags<MutationCtx>, pageId: Id<"pages">): Promise<void> {
    const flag = await this.read(pageId);
    if (flag !== null) await this.ctx.db.delete("flags", flag._id);
  }
}
