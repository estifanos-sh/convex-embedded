/**
 * Collection ({@link DropLaw}): a drop takes tombstones out of every view at its seq, a
 * purge takes a dropped run's bytes out once nothing retained or placed later can read it, and
 * expiry clears a writer's overrides and own-authored-delete marks once its pin reaches them. Which
 * runs qualify is the caller's rule (the `named` watermark, and no override carrying or naming the
 * run); these are the writes. `crates/sequence/src/v2/collect.rs` is the same (`Order::drop_run`,
 * `Order::purge`, `Text::expire`).
 */
import { EmbeddedInvariantError } from "../../lib/error";
import type { Id, Writer } from "../id";
import type { Order } from "./order";
import { Lazy } from "./summary";
import type { Text } from "./text";
import type { Drop as DropLaw } from "../../../../../docs/spec/fields/drops.yaml";

export class Collect {
  /**
   * Drop ids `first..first + len` at head seq `seq`: absent from every view standing past it. The
   * ids are consecutive in their writer's clock; where a replica's order splits them (it still
   * holds a run the dropping replica purged between them), each piece is found by its id.
   */
  static drop(this: void, order: Order, first: Id, len: number, seq: number): void {
    let left = len;
    let id = first;
    while (left > 0) {
      const spot = order.locate(id);
      if (spot === undefined)
        throw new EmbeddedInvariantError("sequence: a drop of an id the order does not hold");
      const count = Math.min(spot.run.len - spot.offset, left);
      order.update(spot.total, spot.total + count, (run) => {
        run.dropped = seq;
      });
      id = id.add(count);
      left -= count;
    }
  }

  /**
   * Purge the dropped items `first..first + len`, consecutive in one run, by contraction: the items
   * they parent take their place under their parent, their subtree rises by as many levels, and
   * they leave. Origins naming them stay as they were.
   */
  static purge(this: void, order: Order, first: Id, len: number): void {
    const spot = order.locate(first);
    if (spot === undefined)
      throw new EmbeddedInvariantError("sequence: a purge of an id the order does not hold");
    if (spot.run.len - spot.offset < len || spot.run.dropped === undefined)
      throw new EmbeddedInvariantError("sequence: a purge of items that are not one dropped run");
    const start = spot.total;
    const count = len;
    const ending = order.end(spot);
    const parent = spot.parent;
    const depth = spot.depth;
    if (start + count < ending)
      order.tag(start + count, ending, new Lazy(undefined, undefined, 0, -len));
    order.remove(start, start + count);
    const end = ending - count;
    let at = start;
    while (at < end) {
      const found = order.find(
        at,
        end,
        (summary) => summary.depth <= depth,
        (run) => run.depth <= depth,
        true,
      );
      if (found === undefined) break;
      order.update(found, found + 1, (run) => {
        run.parent = parent;
      });
      const child = order.seek(found);
      if (child === undefined)
        throw new EmbeddedInvariantError("sequence: a purged run's child past the order");
      at = order.end(child);
    }
  }

  /** Clear `writer`'s overrides and own-authored-delete marks its pin `pin` has reached. */
  static expire(this: void, text: Text, writer: Writer, pin: number): number {
    return text.expire(writer, pin);
  }
}
