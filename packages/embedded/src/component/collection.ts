import type { Infer } from "convex/values";

import { Meter } from "./meter";
import { Pages } from "./pages";
import type { collectionValidator } from "./pass";
import type { Doc, MutationCtx } from "./server";

type Selection = Infer<typeof collectionValidator>;

/**
 * Deletes the selected pages and their members in slices, each within its meter. A page goes only
 * once its last member has, so a slice that stops inside a page leaves the rest for the next one
 * to find by the same read, and no cursor is kept.
 */
export class Collection {
  readonly #meter: Meter;

  constructor(private readonly ctx: MutationCtx) {
    this.#meter = new Meter(ctx);
  }

  /** Collects until the slice's meter is spent; whether any selected page remains. */
  async run(selection: Selection): Promise<boolean> {
    for (;;) {
      if (await this.#meter.spent()) return true;
      const page = await this.#next(selection);
      if (page === null) return "epoch" in selection && (await this.#redemptions(selection.epoch));
      if (await new Pages(this.ctx).forget(this.#meter, page._id)) return true;
      if (await this.#meter.spent()) return true;
      await this.ctx.db.delete("pages", page._id);
    }
  }

  /** Deletes a slice of a retired epoch's redemptions; whether any remain. */
  async #redemptions(epoch: number): Promise<boolean> {
    for (;;) {
      if (await this.#meter.spent()) return true;
      const redemption = await this.ctx.db
        .query("redemptions")
        .withIndex("by_epoch", (q) => q.eq("epoch", epoch))
        .first();
      if (redemption === null) return false;
      await this.ctx.db.delete("redemptions", redemption._id);
    }
  }

  /** A selected page. */
  async #next(selection: Selection): Promise<Doc<"pages"> | null> {
    return "epoch" in selection
      ? await this.ctx.db
          .query("pages")
          .withIndex("by_epoch", (q) => q.eq("epoch", selection.epoch))
          .first()
      : await this.ctx.db
          .query("pages")
          .withIndex("by_replicaid_and_identity", (q) =>
            q.eq("replicaId", selection.replicaId).eq("identity", selection.identity),
          )
          .first();
  }
}
