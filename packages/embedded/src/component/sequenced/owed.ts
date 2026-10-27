import { internal } from "../_generated/api";
import { Meter } from "../meter";
import type { Id, MutationCtx, QueryCtx } from "../server";
import { Detached } from "./detached";
import { Driver } from "./driver";
import { type Handles, Search } from "./search";

/**
 * The work refused handles left (docs/laws/search.md, Handles): each device call that hands the
 * component handles (`check`) has the sequencer start a term with them when a refused one stopped
 * with records queued, and every owed settlement and pass run again with them (`revive`). The call
 * reads on a stale view, conflicting with nothing, and schedules `revive` only when something is
 * owed, so a call costs one read of the owed set and the driver's row.
 */
export class Owed {
  constructor(
    private readonly ctx: MutationCtx,
    private readonly handles: Handles | undefined,
  ) {}

  /** Records what a job's refused handles left: a settlement, or a deleted row's pass. */
  static async add(
    this: void,
    db: MutationCtx["db"],
    owed: { duty: Id<"searchDuties"> } | { field: string },
  ): Promise<void> {
    await db.insert("owed", owed);
  }

  /** Whether a call with `handles` has a revive to schedule. */
  static async due(this: void, db: QueryCtx["db"], handles: Handles): Promise<boolean> {
    return (await db.query("owed").first()) !== null || (await Driver.due(db, handles)) !== null;
  }

  /**
   * A device call's: `revive` scheduled with its handles when something is owed, or when the stale
   * view it reads answers an older snapshot than the call's, which may lack it.
   */
  async check(): Promise<void> {
    const { ctx, handles } = this;
    if (handles === undefined) return;
    const view = await ctx.runQuery(
      internal.sequencer.due,
      { handles },
      { useStaleSnapshot: true },
    );
    if (!view.due && view.snap >= ctx.meta.getSnapshotTs()) return;
    await ctx.scheduler.runAfter(0, internal.sequencer.revive, { handles });
  }

  /** The sequencer woken, and each owed job run again, as the meter allows; the rest go next. */
  async revive(): Promise<void> {
    const { ctx, handles } = this;
    await Driver.wake(ctx, handles);
    const meter = new Meter(ctx);
    const search = new Search(ctx, handles);
    const detached = new Detached(ctx, handles);
    for await (const owed of ctx.db.query("owed")) {
      if (!(await meter.reserve(Meter.STEP))) {
        await ctx.scheduler.runAfter(
          0,
          internal.sequencer.revive,
          handles === undefined ? {} : { handles },
        );
        return;
      }
      if ("duty" in owed) {
        if ((await ctx.db.get("searchDuties", owed.duty)) !== null) await search.revive(owed.duty);
      } else await detached.wake(owed.field);
      await ctx.db.delete("owed", owed._id);
    }
  }
}
