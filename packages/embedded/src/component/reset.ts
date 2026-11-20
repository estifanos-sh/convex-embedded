import { Meter } from "./meter";
import type { Id, MutationCtx } from "./server";
import { CLEARED, Stamp } from "./stamp";
import type { Cost, Slices } from "../../../../docs/spec/sync/reset.md";

/** {@link Slices} */
export class Reset {
  constructor(private readonly ctx: MutationCtx) {}

  /** {@link Cost} */
  async step(stamp: Id<"contracts">, slice: number): Promise<void> {
    const { ctx } = this;
    const row = await ctx.db.query("contracts").first();
    if (row?._id !== stamp || !row.resetting) return;
    const progress = await Stamp.progress(ctx.db, stamp);
    if (progress?.slice !== slice) return;
    const meter = new Meter(ctx);
    const { resume } = progress;
    // A table no longer cleared (a deploy between two slices) resumes nowhere: the slice reads all.
    const from = Math.max(
      0,
      CLEARED.findIndex((table) => table === resume?.table),
    );
    for (const table of CLEARED.slice(from)) {
      const after = table === resume?.table ? resume.after : 0;
      for await (const doc of ctx.db
        .query(table)
        .withIndex("by_creation_time", (q) => q.gte("_creationTime", after))) {
        await ctx.db.delete(doc._id);
        if ((await meter.shortfall(Meter.plus(Meter.STEP, Meter.LINE))) !== undefined) {
          await Stamp.start(ctx, { table, after: doc._creationTime });
          return;
        }
      }
    }
    await ctx.db.patch("contracts", row._id, { resetting: false });
  }
}
