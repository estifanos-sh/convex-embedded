import { v, type Infer } from "convex/values";

import type { internal } from "./_generated/api";
import { Reference } from "../lib/reference";
import type { Id, MutationCtx } from "./server";
import type { Fence } from "../../../../docs/spec/fields/log.yaml";

// By name rather than through `internal`, whose value import is `convex/server`'s API proxy:
// a replica runs the modules that start a pass in the browser.
const RUN = Reference.encode<typeof internal.steps.pass>("steps:pass");

/**
 * The work a pass does: the rows a run dropped, or those a call of the log fenced with its
 * snapshot ({@link Fence}), with where its next step resumes.
 */
export const workValidator = () =>
  v.union(
    v.object({
      pass: v.literal("collect"),
      rows: v.array(
        v.object({ table: v.string(), rowId: v.string(), fields: v.array(v.string()) }),
      ),
      resume: v.optional(
        v.object({
          row: v.number(),
          field: v.number(),
          range: v.number(),
          after: v.optional(v.any()),
        }),
      ),
    }),
    v.object({
      pass: v.literal("fence"),
      snapshot: v.int64(),
      rows: v.array(v.object({ table: v.string(), rowId: v.string() })),
      resume: v.optional(v.object({ row: v.number(), at: v.optional(v.int64()) })),
    }),
  );

export type Work = Infer<ReturnType<typeof workValidator>>;

/**
 * A component pass: one bounded step a mutation, rescheduling itself until its work is done. Its
 * marker (`passes`) is inserted by the transaction that starts it, carries where the next step
 * resumes, and is deleted by the step that finishes. A start reads nothing, so a run that drops
 * rows or a call of the log that fences them spends one insert and one schedule for all of them.
 * The fence passes of a row its records wrote one after another each delete another commit's
 * fences ({@link Fence}); two passes over one row conflict only where both delete the same
 * documents, as a refusal's find and a fold's find of the same gone row, or two calls of the log
 * in one transaction fencing it, start them, a step of one retrying on the other's deletes.
 */
export class Pass {
  constructor(private readonly ctx: MutationCtx) {}

  async start(work: Work): Promise<void> {
    const marker = await this.ctx.db.insert("passes", { work });
    await this.ctx.scheduler.runAfter(0, RUN, { marker });
  }

  /**
   * One step of the pass `marker` holds: `step` does a bounded slice of its work and answers what
   * is left, which the marker carries to the next step, or `null` once it is done.
   */
  async run(marker: Id<"passes">, step: (work: Work) => Promise<Work | null>): Promise<void> {
    const held = await this.ctx.db.get("passes", marker);
    if (held === null) return;
    const left = await step(held.work);
    if (left === null) {
      await this.ctx.db.delete("passes", marker);
      return;
    }
    await this.ctx.db.patch("passes", marker, { work: left });
    await this.ctx.scheduler.runAfter(0, RUN, { marker });
  }
}
