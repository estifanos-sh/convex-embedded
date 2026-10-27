/**
 * Placement on a writer's branch ({@link Pass}): two writes into one gap
 * render in the order they were placed. From the item after the left origin a record passes every
 * item it could not know (placed after its base by another writer, so before the record) that
 * stands in the left origin's subtree, and stops at the first item it knows or at the subtree's
 * end. An item a drop at or before the base took out is absent from the record and passed over
 * ({@link Passed}). The first item the record knew past its left is the one its author saw
 * there, so a record names only its left origin.
 *
 * The order is the origin tree in pre-order, so the left origin's subtree is one interval and its
 * children are its order children: the sibling index is the order tree itself. Known by seq is
 * closed under the order parent (a parent was placed before its child, at a lower ordinal), so the
 * stop is the first present item in the interval whose seq the base knows, one descent pruned by
 * the summary's `earliest`, or one of the writer's own runs placed past the base (`Order.own`),
 * which a record knows whatever their parents. A window drop (`dropped > base`) leaves its item
 * present, which the same descent admits. The destination is the end of the last present item
 * before the stop, one descent from the other end. Each descent is the order's per segment of the
 * branch, so a framed placement, a clone and a tree opened from pages place alike, and none visits
 * the siblings it passes.
 *
 * A placement reads only what its record knew and the parents of what it passes, never a later
 * item's origins, so an entry placed before a record and applied after it lands where the record
 * would have passed it. `crates/sequence/src/v2/integrate.rs` is the same.
 */
import { EmbeddedInvariantError } from "../../lib/error";
import type { Id, Writer } from "../id";
import type { Frame } from "./frame";
import type { Order, Spot } from "./order";
import type { Run } from "./run";
import type { Summary } from "./summary";
import type { Pass } from "../../../../../docs/spec/fields/conflicts.md";
import type { Passed } from "../../../../../docs/spec/fields/drops.md";

/**
 * Where an insert lands: right after its visible left (`cursor`, its shared parent, where the
 * order inserts it; the container's start when none), the visible items before it, its depth, and
 * the item before it in its author's branch (`pred`, an override's target when it is not the
 * visible left).
 */
export interface Placement {
  readonly cursor: Spot | undefined;
  readonly rank: number;
  readonly depth: number;
  readonly pred: Id | undefined;
  /** Order-tree nodes the placement's descents stepped onto. */
  readonly visits: number;
}

/**
 * A run a writer placed as its own past its pin, which a record of that writer at a base before it
 * knows (`Order.own`).
 */
export interface Own {
  readonly writer: Writer;
  readonly seq: number;
  readonly first: Id;
  readonly len: number;
}

/**
 * Placed seqs from here up are a `B`'s fold, past every entry: what a record folds there is its
 * own, and every later record of its writer knows it. `FOLD` and a counter past it stay exact as a
 * JavaScript number.
 */
export const FOLD = 2 ** 52;

export class Integrate {
  /** Whether a record of `writer` at `base` knew a placement of `runWriter` at `seq`. */
  static known(this: void, seq: number, runWriter: Writer, base: number, writer: Writer): boolean {
    return seq <= base || seq >= FOLD || runWriter.equals(writer);
  }

  /** Whether an item a drop took out is absent from a record at `base`. */
  static absent(this: void, dropped: number | undefined, base: number): boolean {
    return dropped !== undefined && dropped <= base;
  }

  constructor(
    readonly order: Order,
    readonly frame: Frame,
    readonly base: number,
  ) {}

  #spot(id: Id): Spot {
    const spot = this.order.locate(id);
    if (spot === undefined)
      throw new EmbeddedInvariantError("sequence: an origin the order does not hold");
    return spot;
  }

  /**
   * The first branch position in `from..to` whose item `accept` takes, by descents `test` and `hit`
   * prune: the run a range enters in its middle is read at the item it enters on.
   */
  #first(
    from: number,
    to: number,
    test: (summary: Summary, shift: number) => boolean,
    hit: (run: Run, shift: number) => boolean,
    accept: (spot: Spot) => boolean,
  ): number | undefined {
    const order = this.order;
    let at = from;
    while (at < to) {
      const found = this.frame.within(at, to, (low, high, shift) =>
        order.find(
          low,
          high,
          (summary) => test(summary, shift),
          (run) => hit(run, shift),
          false,
        ),
      );
      if (found === undefined) return undefined;
      const [position, entered] = found;
      // A run the descent found past where it started begins there, so `hit` read the item.
      if (!entered) return position;
      const spot = this.frame.seek(order, position);
      if (spot === undefined)
        throw new EmbeddedInvariantError("sequence: a branch position past the order");
      if (accept(spot)) return position;
      at = Math.min(position + spot.run.len - spot.offset, this.frame.span(position));
    }
    return undefined;
  }

  /** Integrate an insert whose record resolved its left origin at `leftSpot`. */
  place(leftSpot: Spot | undefined): Placement {
    const order = this.order;
    const reads = order.reads;
    const base = this.base;
    const total = this.frame.total;
    const mine = leftSpot === undefined ? undefined : this.frame.branch(leftSpot.total);
    const start = mine === undefined ? 0 : mine + 1;
    const absent = Integrate.absent;
    // The item right after the origin is the least stop any search answers: when the record knows
    // it, by its seq or as its writer's own, none needs to run.
    const next = start < total ? this.frame.seek(order, start) : undefined;
    const first =
      next !== undefined &&
      !absent(next.run.dropped, base) &&
      (seen(next.tag.seq, base) || order.author(next.run).equals(this.frame.writer));
    // The first item past the left origin's subtree (one no deeper than it) or the record knows by
    // its seq: one descent answers both.
    const depth =
      mine === undefined || leftSpot === undefined
        ? Number.NEGATIVE_INFINITY
        : this.frame.depth(mine, leftSpot);
    const stopped = (spot: Spot): boolean =>
      spot.depth <= depth || (!absent(spot.run.dropped, base) && seen(spot.tag.seq, base));
    let stop = first
      ? start
      : (this.#first(
          start,
          total,
          (summary, shift) =>
            summary.depth + shift <= depth ||
            summary.earliest <= base ||
            summary.latest >= FOLD ||
            summary.dropped > base,
          (run, shift) =>
            run.depth + shift <= depth ||
            (!absent(run.dropped, base) && seen(run.placed.seq, base)),
          stopped,
        ) ?? total);
    if (stop > start) {
      const origin = leftSpot?.id;
      // What stands in the origin's subtree descends from it, so was placed no earlier.
      const floor = leftSpot === undefined ? base : Math.max(base, leftSpot.tag.seq - 1);
      for (const own of order.own.after(this.frame.writer, floor)) {
        const inside =
          origin !== undefined &&
          origin.writer.equals(own.first.writer) &&
          origin.clock >= own.first.clock &&
          origin.clock + 1 < own.first.clock + own.len;
        const at = this.frame.branch(this.#spot(inside ? origin.add(1) : own.first).total);
        if (at >= start && at < stop) stop = at;
      }
    }
    const dest =
      stop > start
        ? (this.frame.withinLast(start, stop, (low, high) =>
            order.last(
              low,
              high,
              (summary) => summary.undropped > 0 || summary.dropped > base,
              (run) => !absent(run.dropped, base),
            ),
          ) ?? start)
        : start;
    // The item before the destination in the branch, as a shared spot: the left origin when
    // nothing was passed.
    let pred: Spot | undefined;
    if (dest === 0) pred = undefined;
    else if (dest === start && leftSpot !== undefined) pred = leftSpot;
    else pred = this.order.seek(this.frame.unbranch(dest - 1));
    let rank: number;
    let canon: Spot | undefined;
    if (pred?.run.visible === true) {
      rank = pred.visible + 1;
      canon = pred;
    } else {
      rank = this.frame.visibleBefore(this.order, dest);
      if (rank > 0) {
        canon = this.order.seekVisible(rank - 1);
        if (canon === undefined)
          throw new EmbeddedInvariantError("sequence: a visible rank past the order");
      }
    }
    return {
      rank,
      depth: canon === undefined ? 0 : canon.depth + 1,
      pred: pred?.id,
      cursor: canon,
      visits: order.reads - reads,
    };
  }
}

/** Whether a record at `base` knows a placement at `seq` by its seq alone. */
function seen(seq: number, base: number): boolean {
  return seq <= base || seq >= FOLD;
}
