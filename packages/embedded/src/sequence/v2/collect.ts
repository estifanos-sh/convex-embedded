/**
 * Collection (architecture v2 §8): a drop takes tombstones out of every view at its seq, a purge
 * takes a dropped run's bytes out once nothing retained or placed later can read it, and expiry
 * clears a writer's overrides and FIX 4 marks once its pin reaches them. Which runs qualify is the
 * caller's rule (§8.2, the `named` watermark, FIX 3); these are the writes.
 * `crates/sequence/src/v2/collect.rs` is the same (`Order::drop_run`, `Order::purge`,
 * `Text::expire`).
 */
import { EmbeddedInvariantError } from "../../lib/error";
import type { Id, Writer } from "../id";
import type { Order } from "./order";
import type { Nodes } from "./store";
import { Lazy } from "./summary";
import type { Text } from "./text";

export class Collect {
  /** Drop ids `first..first + len` at head seq `seq`: absent from every view standing past it. */
  static drop(this: void, order: Order, nodes: Nodes, first: Id, len: number, seq: number): void {
    const spot = order.locate(nodes, first);
    if (spot === undefined)
      throw new EmbeddedInvariantError("sequence: a drop of an id the order does not hold");
    let left = len;
    let at = spot.total;
    while (left > 0) {
      const held = order.seek(nodes, at);
      if (held === undefined) throw new EmbeddedInvariantError("sequence: a drop past the order");
      if (!held.id.equals(first.add(len - left)))
        throw new EmbeddedInvariantError(
          "sequence: a dropped run that is not consecutive in the order",
        );
      const count = Math.min(held.run.len - held.offset, left);
      order.update(nodes, at, at + count, (run) => {
        run.dropped = seq;
      });
      at += count;
      left -= count;
    }
  }

  /**
   * Purge the dropped items `first..first + len`, consecutive in one run, by contraction (§8.3):
   * the items they parent take their place under their parent, their subtree rises by as many
   * levels, and they leave. Origins naming them stay as they were.
   */
  static purge(this: void, order: Order, nodes: Nodes, first: Id, len: number): void {
    const spot = order.locate(nodes, first);
    if (spot === undefined)
      throw new EmbeddedInvariantError("sequence: a purge of an id the order does not hold");
    if (spot.run.len - spot.offset < len || spot.run.dropped === undefined)
      throw new EmbeddedInvariantError("sequence: a purge of items that are not one dropped run");
    const start = spot.total;
    const count = len;
    const ending = order.end(nodes, spot);
    const parent = spot.parent;
    const depth = spot.depth;
    if (start + count < ending)
      order.tag(nodes, start + count, ending, new Lazy(undefined, undefined, 0, -len));
    order.remove(nodes, start, start + count);
    const end = ending - count;
    let at = start;
    while (at < end) {
      const found = order.find(
        nodes,
        at,
        end,
        (summary) => summary.depth <= depth,
        (run) => run.depth <= depth,
        true,
      );
      if (found === undefined) break;
      order.update(nodes, found, found + 1, (run) => {
        run.parent = parent;
      });
      const child = order.seek(nodes, found);
      if (child === undefined)
        throw new EmbeddedInvariantError("sequence: a purged run's child past the order");
      at = order.end(nodes, child);
    }
  }

  /** Clear `writer`'s overrides and FIX 4 marks its pin `pin` has reached (§3.5). */
  static expire(this: void, text: Text, nodes: Nodes, writer: Writer, pin: number): number {
    let gone = 0;
    const kept = [];
    for (const held of text.overrides) {
      if (held.writer.equals(writer) && held.placed.seq <= pin) {
        const spot = text.order.locate(nodes, held.first);
        if (spot !== undefined)
          text.order.update(nodes, spot.total, spot.total + 1, (run) => {
            if (run.extra !== undefined) run.extra.under = undefined;
            run.settle();
          });
        gone += 1;
      } else kept.push(held);
    }
    text.overrides = kept;
    const marks = [];
    for (const mark of text.marks) {
      if (mark.writer.equals(writer) && mark.seq <= pin) {
        const low = text.order.locate(nodes, mark.first);
        const high = text.order.locate(nodes, mark.last);
        if (low !== undefined && high !== undefined)
          text.order.update(nodes, low.total, high.total + 1, (run) => {
            if (run.extra !== undefined)
              run.extra.authored = run.extra.authored.filter(
                ([author, seq]) => !(author.equals(mark.writer) && seq === mark.seq),
              );
            run.settle();
          });
      } else marks.push(mark);
    }
    text.marks = marks;
    return gone;
  }
}
