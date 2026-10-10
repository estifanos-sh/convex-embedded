import { Allowance } from "./allowance";
import type { Doc, Id, MutationCtx, QueryCtx } from "./server";

/**
 * Each page's dirty flag, a small row of its own beside the page, so a write that reaches a page
 * marks it without reading the page's members, and the inbox reads only flags. It also carries
 * the page's generation: each run that rewrites the page files its holders under the next one,
 * and a holder of an earlier generation is stale, pruned after the write (`rows.prune`).
 */
export class Flags<Ctx extends QueryCtx = QueryCtx> {
  constructor(
    private readonly ctx: Ctx,
    private readonly allowance = new Allowance(),
  ) {}

  async read(pageId: Id<"pages">): Promise<Doc<"flags"> | null> {
    const flag = await this.ctx.db
      .query("flags")
      .withIndex("by_pageid", (q) => q.eq("pageId", pageId))
      .first();
    this.allowance.read(flag === null ? [] : [flag]);
    return flag;
  }

  /**
   * Sets the page's flag to `dirty` and moves it to its next generation, creating it with the
   * page's scope at generation 0 when it has none; answers the generation and whether it had one.
   */
  async write(
    this: Flags<MutationCtx>,
    page: Pick<Doc<"pages">, "_id" | "identity" | "replicaId" | "epoch">,
    dirty: boolean,
  ): Promise<{ generation: number; existed: boolean }> {
    const flag = await this.read(page._id);
    if (flag === null) {
      const { identity, replicaId, epoch } = page;
      const document = {
        pageId: page._id,
        ...(identity === undefined ? {} : { identity }),
        replicaId,
        epoch,
        dirty,
        generation: 0,
      };
      await this.ctx.db.insert("flags", document);
      this.allowance.wrote(document);
      return { generation: 0, existed: false };
    }
    const generation = flag.generation + 1;
    await this.ctx.db.patch("flags", flag._id, { dirty, generation });
    this.allowance.wrote(flag);
    return { generation, existed: true };
  }

  /** Marks a page dirty for a holder of `generation`; a stale holder or a page gone marks none. */
  async mark(this: Flags<MutationCtx>, pageId: Id<"pages">, generation: number): Promise<void> {
    const flag = await this.read(pageId);
    if (flag === null || flag.dirty || generation < flag.generation) return;
    await this.ctx.db.patch("flags", flag._id, { dirty: true });
    this.allowance.wrote(flag);
  }

  async delete(this: Flags<MutationCtx>, pageId: Id<"pages">): Promise<void> {
    const flag = await this.read(pageId);
    if (flag === null) return;
    await this.ctx.db.delete("flags", flag._id);
    this.allowance.wrote(flag);
  }
}
