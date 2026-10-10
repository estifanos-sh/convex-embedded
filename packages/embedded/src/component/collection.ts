import { v, type Infer } from "convex/values";

import { Holders } from "./holders";
import type { Doc, MutationCtx } from "./server";

/** Documents one collection slice reads and deletes, well under a mutation's limits. */
export const COLLECT_DOCUMENTS = 4_000;

/** What a collection pass removes: every page of a retired epoch, or of a removed replica. */
export const collectionValidator = v.union(
  v.object({ epoch: v.number() }),
  v.object({ identity: v.optional(v.string()), replicaId: v.string() }),
);

type Selection = Infer<typeof collectionValidator>;

/**
 * Deletes the selected pages and their holders in slices. A page goes only once its last holder
 * has, so a slice that stops inside a page leaves the rest for the next one to find by the same
 * read, and no cursor is kept.
 */
export class Collection {
  #spent = 0;
  readonly #holders: Holders;

  constructor(private readonly ctx: MutationCtx) {
    this.#holders = new Holders(ctx);
  }

  /** Collects until the slice's budget is spent; whether any selected page remains. */
  async run(selection: Selection): Promise<boolean> {
    for (;;) {
      if (this.#spent >= COLLECT_DOCUMENTS) return true;
      const flag = await this.#next(selection);
      if (flag === null) return false;
      // Each holder costs its own document and its cluster's.
      const room = Math.ceil((COLLECT_DOCUMENTS - this.#spent) / 2);
      const held = await this.ctx.db
        .query("holders")
        .withIndex("by_pageid_and_pending", (q) => q.eq("pageId", flag.pageId))
        .take(room);
      for (const holder of held) await this.#holders.remove(holder);
      this.#spent += 2 * held.length + 1;
      if (held.length === room) return true;
      await this.ctx.db.delete("pages", flag.pageId);
      await this.ctx.db.delete("flags", flag._id);
    }
  }

  /** The flag of a selected page, found without reading the page and its members. */
  async #next(selection: Selection): Promise<Doc<"flags"> | null> {
    if ("epoch" in selection) {
      return await this.ctx.db
        .query("flags")
        .withIndex("by_epoch", (q) => q.eq("epoch", selection.epoch))
        .first();
    }
    return await this.ctx.db
      .query("flags")
      .withIndex("by_replicaid_and_identity_and_epoch_and_dirty", (q) =>
        q.eq("replicaId", selection.replicaId).eq("identity", selection.identity),
      )
      .first();
  }
}
