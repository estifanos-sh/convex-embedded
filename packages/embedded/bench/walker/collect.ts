/**
 * Collection in the v2 parity race (architecture v2 §8.2, §8.3), as `walker/v2.ts` and
 * `crates/sequence/examples/parity/v2.rs` run it at the head: a tombstone whose delete and `named`
 * watermark the floor (every device's pin) has passed is dropped by an entry of its own, which
 * every device applies, unless a record still in flight names it (an origin or a delete's end:
 * §8.2's rule 2) or it lies in the gap after an in-flight insert's left, where that insert's
 * derived right origin can lie once placed, and a dropped run the floor and its `named` watermark have passed is purged at
 * the head unless an override carries it or names it (FIX 3). Devices never purge.
 */
import { EmbeddedInvariantError } from "../../src/lib/error";
import type { Id } from "../../src/sequence/id";
import { Collect } from "../../src/sequence/v2/collect";
import type { Order } from "../../src/sequence/v2/order";
import type { Run } from "../../src/sequence/v2/run";
import type { Text } from "../../src/sequence/v2/text";

/** A dropped stretch: its first id and its length. */
export type Dropped = readonly [Id, number];

/** Positions `from..to` of the order. */
export type Gap = readonly [number, number];

export class Collector {
  /**
   * The tombstones the head may drop at `floor`, a run's rest at a time: none in a run that holds
   * an id a record in flight names (`held`), or that meets the gap after an in-flight insert's left
   * (`gaps`), where its placement's derived right origin can lie.
   */
  static drops(
    this: void,
    text: Text,
    floor: number,
    held: readonly Id[],
    gaps: readonly Gap[],
  ): Dropped[] {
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
      if (!gaps.some(([from, to]) => found < to && found + len > from)) out.push([spot.id, len]);
      at = found + len;
    }
    return out;
  }

  /** Drop `drops` at `seq`, a stretch of ids `order` holds consecutively at a time. */
  static drop(this: void, order: Order, drops: readonly Dropped[], seq: number): void {
    for (const [first, len] of drops) {
      let done = 0;
      while (done < len) {
        const id = first.add(done);
        const spot = order.locate(id);
        if (spot === undefined)
          throw new EmbeddedInvariantError("collect: a drop of an id not held");
        const count = Math.min(spot.run.len - spot.offset, len - done);
        Collect.drop(order, id, count, seq);
        done += count;
      }
    }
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
