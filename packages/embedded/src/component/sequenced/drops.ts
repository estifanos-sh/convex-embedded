import type { Id } from "../../sequence/id";
import { Collect } from "../../sequence/v2/collect";
import type { Run } from "../../sequence/v2/run";
import type { Text } from "../../sequence/v2/text";

/**
 * Collection as a causal event (architecture v2 §8.2, §8.3), at a text's head. A tombstone whose
 * delete and `named` watermark the floor has passed, and that no queued record names (`Named`), is
 * dropped: an entry of its own takes it out
 * of every view at its seq, and a record standing below reads through it (FIX 2). A dropped run is
 * purged once the floor has passed its drop and its `named` watermark, unless an override carries
 * it or names it (FIX 3): its children take its place, and it leaves. A run the floor has not
 * passed costs a descent each time it is passed over, so the runs retained, which the floor keeps
 * few (§8.2), bound the work.
 */
export class Drops {
  /** The tombstones the floor has passed, which a drop may take: each run's first id and length. */
  static due(this: void, text: Text, floor: number): [Id, number][] {
    const order = text.order;
    const runs: [Id, number][] = [];
    let at = 0;
    for (;;) {
      const found = order.find(
        at,
        order.total,
        (summary) => summary.undropped > summary.visible,
        (run) =>
          !run.visible &&
          run.retracted === undefined &&
          run.dropped === undefined &&
          run.removed <= floor &&
          run.named <= floor,
        false,
      );
      if (found === undefined) break;
      const spot = order.seek(found);
      if (spot === undefined) break;
      const len = spot.run.len - spot.offset;
      runs.push([spot.id, len]);
      at = found + len;
    }
    return runs;
  }

  /** Drop `runs` at `seq`. */
  static drop(this: void, text: Text, runs: readonly [Id, number][], seq: number): void {
    for (const [first, len] of runs) Collect.drop(text.order, first, len, seq);
  }

  /** Purge the dropped runs the floor has passed that no override holds; answers how many. */
  static purge(this: void, text: Text, floor: number): number {
    const order = text.order;
    const held: Id[] = [];
    for (const override of text.overrides) {
      held.push(override.first);
      if (override.under.kind === "after") held.push(override.under.id);
    }
    const holds = (run: Run) => held.some((id) => run.offset(id) !== undefined);
    let purged = 0;
    let at = 0;
    for (;;) {
      const found = order.find(
        at,
        order.total,
        (summary) => summary.undropped < summary.total,
        (run) =>
          run.dropped !== undefined && run.dropped <= floor && run.named <= floor && !holds(run),
        true,
      );
      if (found === undefined) break;
      const spot = order.seek(found);
      if (spot === undefined) break;
      Collect.purge(order, spot.id, spot.run.len);
      purged += 1;
      at = found;
    }
    return purged;
  }
}
