import { v, type Infer } from "convex/values";

import type { internal } from "./_generated/api";
import { Reference } from "../lib/reference";
import type { MutationCtx } from "./server";

// By name rather than through `internal`, whose value import is `convex/server`'s API proxy:
// a replica runs the modules that start a pass in the browser.
const RUN = Reference.make<typeof internal.steps.pass>("steps:pass");

/** What a collection pass removes: every page of a retired era, or of a removed replica. */
export const collectionValidator = v.union(
  v.object({ era: v.number() }),
  v.object({ identity: v.optional(v.string()), replicaId: v.string() }),
);

/** The work a pass does, with where its next step resumes. */
export const workValidator = v.union(
  // A deleted page's members.
  v.object({ pass: v.literal("prune"), pageId: v.id("pages") }),
  // The pages a collection selects, and their members.
  v.object({ pass: v.literal("release"), selection: collectionValidator }),
  // What an ended join held (`Joins`).
  v.object({ pass: v.literal("sweep"), join: v.id("joins") }),
  // The heads past `after`, by field, that an audit checks.
  v.object({ pass: v.literal("audit"), repair: v.boolean(), after: v.optional(v.string()) }),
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

  /** The one pass a work names: per page, selection or join. */
  static #key(work: Work): string {
    switch (work.pass) {
      case "prune":
        return `${work.pass}:${work.pageId}`;
      case "release":
        return "era" in work.selection
          ? `release:era:${work.selection.era}`
          : `release:replica:${JSON.stringify([work.selection.identity ?? null, work.selection.replicaId])}`;
      case "sweep":
        return `sweep:${work.join}`;
      case "audit":
        return "audit";
    }
  }
}
