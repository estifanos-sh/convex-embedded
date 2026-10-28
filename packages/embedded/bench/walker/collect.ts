/**
 * Collection in the v2 parity race ({@link PurgeLaw}), as `walker/v2.ts` and
 * `crates/bench/src/merge/v2.rs` run it at the head: a tombstone whose delete and `named`
 * watermark the floor (every device's pin) has passed is dropped by an entry at the ordinal of the
 * commit it rides with, which every device applies, unless a record still in flight names it (a
 * left origin or a delete's end), and a dropped run whose drop the floor has reached and whose
 * `named` watermark it has passed is purged at the head unless an override carries it or names it.
 * Devices never purge.
 */
import { EmbeddedInvariantError } from "../../src/lib/error";
import type { Id } from "../../src/sequence/id";
import { Collect } from "../../src/sequence/v2/collect";
import type { Order } from "../../src/sequence/v2/order";
import type { Run } from "../../src/sequence/v2/run";
import type { Text } from "../../src/sequence/v2/text";
import type { Purge as PurgeLaw } from "../../../../docs/spec/fields/drops.yaml";

/** A dropped stretch: its first id and its length. */
export type Dropped = readonly [Id, number];

export class Collector {
  /**
   * The tombstones the head may drop at `floor`, a run's rest at a time: none in a run that holds
   * an id a record in flight names (`held`).
   */
  static drops(this: void, text: Text, floor: number, held: readonly Id[]): Dropped[] {
    const order = text.order;
    const out: Dropped[] = [];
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
          run.named <= floor &&
          !held.some((id) => run.offset(id) !== undefined),
        false,
      );
      if (found === undefined) break;
      const spot = order.seek(found);
      if (spot === undefined)
        throw new EmbeddedInvariantError("collect: a found run past the order");
      const len = spot.run.len - spot.offset;
      out.push([spot.id, len]);
      at = found + len;
    }
    return out;
  }

  /** Drop `drops` at `seq`. */
  static drop(this: void, order: Order, drops: readonly Dropped[], seq: number): void {
    for (const [first, len] of drops) Collect.drop(order, first, len, seq);
  }

  /** Purge every dropped run the floor and its `named` watermark have passed; answers how many. */
  static purge(this: void, text: Text, floor: number): number {
    const order = text.order;
    const held: Id[] = [];
    for (const override of text.overrides) {
      held.push(override.first);
      if (override.under.kind === "after") held.push(override.under.id);
    }
    const holds = (run: Run): boolean => held.some((id) => run.offset(id) !== undefined);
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
      if (spot === undefined)
        throw new EmbeddedInvariantError("collect: a found run past the order");
      Collect.purge(order, spot.id, spot.run.len);
      purged += 1;
      at = found;
    }
    return purged;
  }
}
