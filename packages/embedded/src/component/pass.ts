import { v, type Infer } from "convex/values";

import type { internal } from "./_generated/api";
import { Reference } from "../lib/reference";
import type { MutationCtx } from "./server";

// By name rather than through `internal`, whose value import is `convex/server`'s API proxy:
// a replica runs the modules that start a pass in the browser.
const RUN = Reference.make<typeof internal.rows.pass>("rows:pass");

/** What a collection pass removes: every page of a retired epoch, or of a removed replica. */
export const collectionValidator = v.union(
  v.object({ epoch: v.number() }),
  v.object({ identity: v.optional(v.string()), replicaId: v.string() }),
);

/** The work a pass does, with where its next step resumes. */
export const workValidator = v.union(
  // A field's superseded checkpoints and the log below its image floor.
  v.object({ pass: v.literal("collect"), fieldId: v.id("fields"), limit: v.number() }),
  // Blobs nothing names, then chunks whose blob is gone.
  v.object({ pass: v.literal("orphans"), cursor: v.union(v.string(), v.null()) }),
  // Clusters their last holder left.
  v.object({ pass: v.literal("clusters") }),
  // A page's pending holders, filed as the clusters they bridge merge.
  v.object({ pass: v.literal("place"), pageId: v.id("pages"), settled: v.boolean() }),
  // A page's holders of generations before its flag's, or all of them once it is gone.
  v.object({ pass: v.literal("prune"), pageId: v.id("pages") }),
  // The pages a collection selects, and their holders.
  v.object({ pass: v.literal("release"), selection: collectionValidator }),
  // Every page that read a table, dirtied.
  v.object({ pass: v.literal("touch"), table: v.string() }),
);

export type Work = Infer<typeof workValidator>;

/**
 * A component pass: one bounded step a mutation, rescheduling itself until its work is done. Its
 * marker (`passes`, by key) is written in the transaction that starts it, carries where the next
 * step resumes, and is deleted by the step that finishes. So a pass started while its marker
 * stands does nothing: two starts racing serialize on the marker, and one finds the other's.
 */
export class Pass {
  constructor(private readonly ctx: MutationCtx) {}

  /** Starts `work`'s pass unless it is under way. */
  async start(work: Work): Promise<void> {
    const key = Pass.#key(work);
    if ((await this.#marker(key)) !== null) return;
    await this.ctx.db.insert("passes", { key, work });
    await this.ctx.scheduler.runAfter(0, RUN, { key });
  }

  /**
   * One step of the pass `key` names: `step` does a bounded slice of its work and answers what
   * is left, which the marker carries to the next step, or `null` once it is done.
   */
  async run(key: string, step: (work: Work) => Promise<Work | null>): Promise<void> {
    const marker = await this.#marker(key);
    if (marker === null) return;
    const left = await step(marker.work);
    if (left === null) {
      await this.ctx.db.delete("passes", marker._id);
      return;
    }
    await this.ctx.db.patch("passes", marker._id, { work: left });
    await this.ctx.scheduler.runAfter(0, RUN, { key });
  }

  async #marker(key: string) {
    return await this.ctx.db
      .query("passes")
      .withIndex("by_key", (q) => q.eq("key", key))
      .unique();
  }

  /** The one pass a work names: per field, page, table or selection, and the sweeps one each. */
  static #key(work: Work): string {
    switch (work.pass) {
      case "collect":
        return `collect:${work.fieldId}`;
      case "orphans":
      case "clusters":
        return work.pass;
      case "place":
      case "prune":
        return `${work.pass}:${work.pageId}`;
      case "release":
        return "epoch" in work.selection
          ? `release:epoch:${work.selection.epoch}`
          : `release:replica:${JSON.stringify([work.selection.identity ?? null, work.selection.replicaId])}`;
      case "touch":
        return `touch:${work.table}`;
    }
  }
}
