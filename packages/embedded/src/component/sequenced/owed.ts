import { internal } from "../_generated/api";
import type { Id, MutationCtx } from "../server";
import type { Handles } from "./handles";
import type { Revive } from "../../../../../docs/spec/search/handles.yaml";

/**
 * The work refused handles left ({@link Revive}): each device call that hands the
 * component handles (`check`) has the sequencer start a term with them when a refused one stopped
 * with records queued, and every owed settlement and pass run again with them
 * (`Driver.revive`). The call reads the owed set in its own transaction, which only a refused
 * job's `add` and a revive write, never a push; and whether a term is due on a stale view,
 * conflicting with nothing. A record queued past that view woke the driver itself when it was
 * queued. It schedules `Driver.revive` only
 * when something is due, so a call costs one read of the owed set and the driver's row.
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

  /** A device call's: `revive` scheduled with its handles when a term or anything owed is due. */
  async check(): Promise<void> {
    const { ctx, handles } = this;
    if (handles === undefined) return;
    const wake = await ctx.runQuery(
      internal.sequencer.due,
      { handles },
      { useStaleSnapshot: true },
    );
    if (!wake && (await ctx.db.query("owed").first()) === null) return;
    await ctx.scheduler.runAfter(0, internal.sequencer.revive, { handles, wake });
  }
}
