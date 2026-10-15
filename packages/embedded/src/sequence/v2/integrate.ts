/**
 * Placement by `FugueMax` (YjsMod, `arch/spike-summary/vendor/sequence/src/rlanes.rs` `insert`) on
 * a writer's branch: the scan from the item after the left origin up to the right origin passes
 * only what the record could not know (placed after its base by another writer), and stops at the
 * first item it knows. An item a drop at or before the base took out is absent from the record and
 * passed over; a right origin reads through every drop (FIX 2). An item of another writer reads its
 * origins from the branch's tree: its left is its parent, its right the first item placed before it
 * that follows its subtree.
 *
 * The scan's tie-break on placement order never decides here: a record is integrated after every
 * entry its scan can meet, and its own earlier items are known, so the item being placed always
 * sorts after the item it is compared with. `crates/sequence/src/v2/integrate.rs` is the same.
 */
import { EmbeddedInvariantError } from "../../lib/error";
import type { Id, Writer } from "../id";
import type { Frame } from "./frame";
import type { Order, Spot } from "./order";
import type { Nodes } from "./store";
import { Tag } from "./tag";

/**
 * Where an insert lands: the shared position it goes to (right after its visible left), the
 * visible items before it, its visible left (`canon`, its shared parent) and the item before it in
 * its author's branch (`pred`, an override's target when it is not `canon`).
 */
export interface Placement {
  readonly at: number;
  readonly rank: number;
  readonly depth: number;
  readonly canon: Id | undefined;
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
    readonly nodes: Nodes,
    readonly frame: Frame,
    readonly base: number,
  ) {}

  #known(spot: Spot): boolean {
    return Integrate.known(spot.tag.seq, spot.run.author, this.base, this.frame.writer);
  }

  #absent(spot: Spot): boolean {
    return Integrate.absent(spot.run.dropped, this.base);
  }

  #spot(id: Id): Spot {
    const spot = this.order.locate(this.nodes, id);
    if (spot === undefined)
      throw new EmbeddedInvariantError("sequence: an origin the order does not hold");
    return spot;
  }

  #position(id: Id): number {
    return this.frame.branch(this.#spot(id).total);
  }

  /**
   * The right origin, in the branch, of the item at branch position `at`: the first item placed
   * before it that follows its subtree, read through drops.
   */
  #right(at: number, spot: Spot): number {
    const total = this.frame.total;
    let end = this.frame.end(this.order, this.nodes, at, spot.depth);
    while (end < total) {
      const next = this.frame.seek(this.order, this.nodes, end);
      if (next === undefined)
        throw new EmbeddedInvariantError("sequence: a branch position past the order");
      if (Tag.compare(next.tag, spot.tag) <= 0) break;
      end = this.frame.end(this.order, this.nodes, end, next.depth);
    }
    return this.frame.undropped(this.order, this.nodes, end);
  }

  /** Integrate an insert whose record resolved `left` and `right`. */
  place(left: Id | undefined, right: Id | undefined): Placement {
    const total = this.frame.total;
    const leftSpot = left === undefined ? undefined : this.#spot(left);
    const myLeft = leftSpot === undefined ? undefined : this.frame.branch(leftSpot.total);
    const start = myLeft === undefined ? 0 : myLeft + 1;
    let rightAt = total;
    if (right !== undefined) {
      const spot = this.#spot(right);
      const raw = this.frame.branch(spot.total);
      rightAt =
        spot.run.dropped === undefined ? raw : this.frame.undropped(this.order, this.nodes, raw);
    }
    const mine = myLeft ?? -1;
    let dest = start;
    let passed = start;
    let scanning = false;
    let at = start;
    let scanned = 0;
    for (;;) {
      if (!scanning) dest = passed;
      if (at >= total || at === rightAt) break;
      const spot = this.frame.seek(this.order, this.nodes, at);
      if (spot === undefined)
        throw new EmbeddedInvariantError("sequence: a branch position past the order");
      if (this.#absent(spot)) {
        at = Math.min(
          this.frame.present(this.order, this.nodes, at, this.base),
          Math.max(rightAt, at + 1),
        );
        continue;
      }
      if (this.#known(spot)) break;
      scanned += 1;
      const parent = spot.parent;
      const theirs = parent === undefined ? -1 : this.#position(parent);
      if (theirs < mine) break;
      if (theirs === mine) scanning = this.#right(at, spot) < rightAt;
      const rest = spot.run.len - spot.offset;
      let next = Math.min(at + rest, this.frame.span(at));
      if (rightAt > at) next = Math.min(next, rightAt);
      at = next;
      passed = at;
    }
    // The item before the destination in the branch, as a shared spot: the left origin when
    // nothing was passed.
    let pred: Spot | undefined;
    if (dest === 0) pred = undefined;
    else if (dest === start && leftSpot !== undefined) pred = leftSpot;
    else pred = this.order.seek(this.nodes, this.frame.unbranch(dest - 1));
    let rank: number;
    let canon: Spot | undefined;
    if (pred?.run.visible === true) {
      rank = pred.visible + 1;
      canon = pred;
    } else {
      rank = this.frame.visibleBefore(this.order, this.nodes, dest);
      if (rank > 0) {
        canon = this.order.seekVisible(this.nodes, rank - 1);
        if (canon === undefined)
          throw new EmbeddedInvariantError("sequence: a visible rank past the order");
      }
    }
    return {
      at: canon === undefined ? 0 : canon.total + 1,
      rank,
      depth: canon === undefined ? 0 : canon.depth + 1,
      canon: canon?.id,
      pred: pred?.id,
      scanned,
    };
  }
}
