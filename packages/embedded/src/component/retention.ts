import type { Infer } from "convex/values";

import { Effects } from "./merge/effect";
import { Fields } from "./merge/field";
import type { collectedValidator, retentionReasonValidator } from "./model";
import type { Doc, Id, MutationCtx } from "./server";
import { read as readTime } from "./time";

type Reason = Infer<typeof retentionReasonValidator>;
type Collected = Infer<typeof collectedValidator>;
type Hold = Doc<"holds">;

/**
 * The retention floor of hosted merge history. A field's current epoch and its latest checkpoint
 * are canonical and never collected; an earlier epoch, or a checkpoint a later fold superseded, is
 * collected only once no unexpired hold names it. Collection deletes at most `limit` rows a call
 * and derives its next step from what is left, so a pass that stops anywhere resumes by running
 * again.
 */
export class Retention {
  readonly #fields: Fields<MutationCtx>;
  readonly #effects: Effects<MutationCtx>;

  constructor(private readonly ctx: MutationCtx) {
    this.#fields = new Fields(ctx);
    this.#effects = new Effects(ctx);
  }

  async hold(args: {
    fieldId: Id<"fields">;
    epoch: number;
    reason: Reason;
    checkpointId?: Id<"checkpoints">;
    ttlMs: number;
  }): Promise<Id<"holds">> {
    const { ttlMs, ...held } = args;
    return await this.ctx.db.insert("holds", { ...held, expiresAt: readTime() + ttlMs });
  }

  async release(holdId: Id<"holds">): Promise<void> {
    if (await this.ctx.db.get("holds", holdId)) await this.ctx.db.delete("holds", holdId);
  }

  /** The unexpired holds on one field epoch, whole-epoch holds and checkpoint holds alike. */
  async holds(fieldId: Id<"fields">, epoch: number): Promise<Hold[]> {
    const now = readTime();
    const rows = await this.ctx.db
      .query("holds")
      .withIndex("by_fieldid_and_epoch", (q) => q.eq("fieldId", fieldId).eq("epoch", epoch))
      .collect();
    return rows.filter((row) => row.expiresAt >= now);
  }

  /** Whether an unexpired hold names this checkpoint or its whole epoch. */
  async protects(checkpoint: Doc<"checkpoints">): Promise<boolean> {
    const holds = await this.holds(checkpoint.fieldId, checkpoint.epoch);
    return holds.some(
      (hold) => hold.checkpointId === undefined || hold.checkpointId === checkpoint._id,
    );
  }

  async collect(fieldId: Id<"fields">, limit: number): Promise<Collected> {
    if (!Number.isSafeInteger(limit) || limit < 1 || limit > 4096) {
      throw new Error("A collection limit must be an integer from 1 to 4096.");
    }
    const field = await this.ctx.db.get("fields", fieldId);
    if (field === null) return { deleted: 0, isDone: true, held: [], invalidated: [] };
    let budget = limit;
    const held: Collected["held"] = [];
    const invalidated: Collected["invalidated"] = [];
    for (let epoch = 0; epoch <= field.epoch; epoch += 1) {
      const holds = await this.holds(fieldId, epoch);
      const whole = holds.filter((hold) => hold.checkpointId === undefined);
      const pinned = new Set(holds.flatMap((hold) => hold.checkpointId ?? []));
      for (const hold of holds) {
        held.push({
          epoch,
          reason: hold.reason,
          ...(hold.checkpointId === undefined ? {} : { checkpointId: hold.checkpointId }),
        });
      }
      if (whole.length > 0) continue;
      const current = epoch === field.epoch;
      const latest = current ? await this.#fields.checkpoint(field) : undefined;
      const checkpoints = await this.ctx.db
        .query("checkpoints")
        .withIndex("by_fieldid_and_epoch_and_throughcursor", (q) =>
          q.eq("fieldId", fieldId).eq("epoch", epoch),
        )
        .collect();
      for (const checkpoint of checkpoints) {
        if (checkpoint._id === latest?._id || pinned.has(checkpoint._id)) continue;
        if (budget <= 0) return this.#result(limit, budget, false, held, invalidated);
        const removed = await this.#fields.checkpointRemove(checkpoint, budget);
        budget -= removed.deleted;
        if (!removed.isDone) return this.#result(limit, budget, false, held, invalidated);
        invalidated.push(checkpoint._id);
      }
      // The current epoch's log and clock are canonical: a pull, a replay, and admission read them.
      if (current || pinned.size > 0) continue;
      for (const table of ["effects", "groups"] as const) {
        if (budget <= 0) return this.#result(limit, budget, false, held, invalidated);
        const removed =
          table === "effects"
            ? await this.#effects.remove(fieldId, epoch, budget)
            : await this.#groups(fieldId, epoch, budget);
        budget -= removed.deleted;
        if (!removed.isDone) return this.#result(limit, budget, false, held, invalidated);
      }
    }
    return this.#result(limit, budget, true, held, invalidated);
  }

  #result(
    limit: number,
    budget: number,
    isDone: boolean,
    held: Collected["held"],
    invalidated: Collected["invalidated"],
  ): Collected {
    return { deleted: limit - budget, isDone, held, invalidated };
  }

  async #groups(
    fieldId: Id<"fields">,
    epoch: number,
    limit: number,
  ): Promise<{ deleted: number; isDone: boolean }> {
    const rows = await this.ctx.db
      .query("groups")
      .withIndex("by_fieldid_and_epoch_and_groupid", (q) =>
        q.eq("fieldId", fieldId).eq("epoch", epoch),
      )
      .take(limit + 1);
    const page = rows.slice(0, limit);
    for (const row of page) await this.ctx.db.delete("groups", row._id);
    return { deleted: page.length, isDone: rows.length <= limit };
  }
}
