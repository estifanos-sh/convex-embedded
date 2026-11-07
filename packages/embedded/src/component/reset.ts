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
    for (const table of CLEARED)
      for await (const doc of ctx.db.query(table)) {
        await ctx.db.delete(doc._id);
        if ((await meter.shortfall(Meter.plus(Meter.STEP, Meter.LINE))) !== undefined) {
          await Stamp.start(ctx);
          return;
        }
      }
    await ctx.db.patch("contracts", row._id, { resetting: false });
  }
}
