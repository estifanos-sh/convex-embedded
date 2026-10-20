/**
 * Placement on a writer's branch (docs/laws/conflicts.md, Positions): two writes into one gap
 * render in the order they were placed. The scan from the item after the left origin passes every
 * item the record could not know (placed after its base by another writer, so before the record)
 * that stands in the left origin's subtree, and stops at the first item it knows or at an item
 * outside that subtree. An item a drop at or before the base took out is absent from the record
 * and passed over (docs/laws/retention.md). The first item the record knew past its left is the
 * one its author saw there, so a record names only its left origin.
 *
 * A placement reads only what its record knew and the parents of what it passes, never a later
 * item's origins, so an entry placed before a record and applied after it lands where the record
 * would have passed it. `crates/sequence/src/v2/integrate.rs` is the same.
 */
import { EmbeddedInvariantError } from "../../lib/error";
import type { Id, Writer } from "../id";
import type { Frame } from "./frame";
import type { Order, Spot } from "./order";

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
  /** Items the scan compared with. */
  readonly scanned: number;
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

  #known(spot: Spot): boolean {
    return Integrate.known(spot.tag.seq, this.order.author(spot.run), this.base, this.frame.writer);
  }

  #absent(spot: Spot): boolean {
    return Integrate.absent(spot.run.dropped, this.base);
  }

  #spot(id: Id): Spot {
    const spot = this.order.locate(id);
    if (spot === undefined)
      throw new EmbeddedInvariantError("sequence: an origin the order does not hold");
    return spot;
  }

  #position(id: Id): number {
    return this.frame.branch(this.#spot(id).total);
  }

  /** Integrate an insert whose record resolved its left origin at `leftSpot`. */
  place(leftSpot: Spot | undefined): Placement {
    const total = this.frame.total;
    const myLeft = leftSpot === undefined ? undefined : this.frame.branch(leftSpot.total);
    const start = myLeft === undefined ? 0 : myLeft + 1;
    const mine = myLeft ?? -1;
    let dest = start;
    let at = start;
    let scanned = 0;
    while (at < total) {
      const spot = this.frame.seek(this.order, at);
      if (spot === undefined)
        throw new EmbeddedInvariantError("sequence: a branch position past the order");
      if (this.#absent(spot)) {
        at = this.frame.present(this.order, at, this.base);
        continue;
      }
      if (this.#known(spot)) break;
      scanned += 1;
      const parent = spot.parent;
      const theirs = parent === undefined ? -1 : this.#position(parent);
      if (theirs < mine) break;
      at = Math.min(at + spot.run.len - spot.offset, this.frame.span(at));
      dest = at;
    }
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
      scanned,
    };
  }
}
