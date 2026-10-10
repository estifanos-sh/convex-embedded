import { v, type Infer } from "convex/values";

import { Allowance } from "./allowance";
import { Holders } from "./holders";
import type { Doc, MutationCtx } from "./server";

/** Holders one range of a collection slice reads. */
const COLLECT_HOLDERS = 256;

/** What a collection pass removes: every page of a retired epoch, or of a removed replica. */
export const collectionValidator = v.union(
  v.object({ epoch: v.number() }),
  v.object({ identity: v.optional(v.string()), replicaId: v.string() }),
);

type Selection = Infer<typeof collectionValidator>;

/**
 * Deletes the selected pages and their holders in slices, each within its allowance. A page goes
 * only once its last holder has, so a slice that stops inside a page leaves the rest for the next
 * one to find by the same read, and no cursor is kept.
 */
export class Collection {
  readonly #allowance: Allowance;
  readonly #holders: Holders;

  constructor(private readonly ctx: MutationCtx) {
    this.#allowance = new Allowance(ctx);
    this.#holders = new Holders(ctx, this.#allowance);
  }

  /** Collects until the slice's allowance is spent; whether any selected page remains. */
  async run(selection: Selection): Promise<boolean> {
    for (;;) {
      if (await this.#allowance.spent()) return true;
      const flag = await this.#next(selection);
      if (flag === null) return "epoch" in selection && (await this.#redemptions(selection.epoch));
      for (;;) {
        const room = await this.#allowance.room(COLLECT_HOLDERS);
        if (room === 0) return true;
        const held = await this.ctx.db
          .query("holders")
          .withIndex("by_pageid_and_pending", (q) => q.eq("pageId", flag.pageId))
          .take(room);
        for (const holder of held) {
          if (await this.#allowance.spent()) return true;
          await this.#holders.remove(holder);
        }
        if (held.length < room) break;
      }
      if (await this.#allowance.spent()) return true;
      await this.ctx.db.delete("pages", flag.pageId);
      await this.ctx.db.delete("flags", flag._id);
    }
  }

  /** Deletes a slice of a retired epoch's redemptions; whether any remain. */
  async #redemptions(epoch: number): Promise<boolean> {
    const room = await this.#allowance.room(COLLECT_HOLDERS);
    if (room === 0) return true;
    const spent = await this.ctx.db
      .query("redemptions")
      .withIndex("by_epoch", (q) => q.eq("epoch", epoch))
      .take(room);
    for (const redemption of spent) await this.ctx.db.delete("redemptions", redemption._id);
    return spent.length === room;
  }

  /** The flag of a selected page, found without reading the page and its members. */
  async #next(selection: Selection): Promise<Doc<"flags"> | null> {
    const flag =
      "epoch" in selection
        ? await this.ctx.db
            .query("flags")
            .withIndex("by_epoch", (q) => q.eq("epoch", selection.epoch))
            .first()
        : await this.ctx.db
            .query("flags")
            .withIndex("by_replicaid_and_identity_and_epoch_and_dirty", (q) =>
              q.eq("replicaId", selection.replicaId).eq("identity", selection.identity),
            )
            .first();
    return flag;
  }
}
