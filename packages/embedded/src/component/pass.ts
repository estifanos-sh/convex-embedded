import { v, type Infer } from "convex/values";

import type { internal } from "./_generated/api";
import { Reference } from "../lib/reference";
import type { Id, MutationCtx } from "./server";
import type { Fence } from "../../../../docs/spec/fields/log.yaml";

// docs/spec/runtime/modules.yaml, References
const RUN = Reference.encode<typeof internal.steps.pass>("steps:pass");

/** {@link Fence} */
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
      gone: v.optional(v.number()),
    }),
    v.object({
      pass: v.literal("fence"),
      snapshot: v.int64(),
      rows: v.array(v.object({ table: v.string(), rowId: v.string() })),
      resume: v.optional(v.object({ row: v.number(), at: v.optional(v.int64()) })),
    }),
  );

export type Work = Infer<ReturnType<typeof workValidator>>;

/** {@link Fence} */
export class Pass {
  constructor(private readonly ctx: MutationCtx) {}

  async start(work: Work): Promise<void> {
    const marker = await this.ctx.db.insert("passes", { work });
    await this.ctx.scheduler.runAfter(0, RUN, { marker });
  }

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
