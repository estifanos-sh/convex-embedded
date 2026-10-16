import type { ClockSurface } from "../storage/types";

/**
 * A run's `ctx.meta.getSnapshotTs()`, shared with every query and mutation it nests, as Convex's
 * is (convex-js `server/meta.ts`): the store's commit-timestamp floor, on the clock
 * `db.vars.commitTs` uses. Every row the run can read carries a commit timestamp at or below it,
 * and every commit after it, the run's own included, allocates one past it. It is read on the
 * first ask and fixed after: a mutation holds the store's gate and queue for its run, so nothing
 * moves the floor under it, and a run that never asks reads nothing.
 */
export class Snapshot {
  #ts: bigint | undefined;

  constructor(private readonly clock: ClockSurface) {}

  read(): bigint {
    return (this.#ts ??= this.clock.commit.read());
  }
}
