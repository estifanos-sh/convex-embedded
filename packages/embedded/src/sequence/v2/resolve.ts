/**
 * Positions on `B` to identities, and a framed range back to the identities it names
 * (docs/laws/fields.md). A range is two ids and the frame it is read in: exactly the items visible
 * in its record's `B` between them. At the head, or on a later `B`, it names the items between them
 * that the record knew and that still render, split into maximal intervals by the items it did not
 * know (concurrent ones, which a delete leaves and a mark does not cover). The branches show one
 * visible order, so the shared order answers. `crates/sequence/src/v2/resolve.rs` is the same.
 */
import { EmbeddedInvariantError } from "../../lib/error";
import type { Id, Writer } from "../id";
import type { Frame } from "./frame";
import { FOLD } from "./integrate";
import type { Order, Spot } from "./order";
import type { Run } from "./run";
import type { Summary } from "./summary";

/**
 * A selection as a record carries it: its first and last identities, and the index of the edit it
 * was read after.
 */
export interface Range {
  readonly first: Id;
  readonly last: Id;
  readonly frame: number;
}

/** A maximal run of consecutive selected items, as a canonical op names it. */
export interface Interval {
  readonly first: Id;
  readonly last: Id;
}

/** One writer's reads at one base. */
export class Resolve {
  constructor(
    readonly order: Order,
    readonly writer: Writer,
    readonly base: number,
  ) {}

  /**
   * The origins of an insert at visible rank `rank` on `frame`: the visible item before it, and the
   * item after that in the branch, tombstones included, that the base holds.
   */
  gap(frame: Frame, rank: number): readonly [Spot | undefined, Spot | undefined] {
    // The right origin's depth is its branch's; only its place and drop are read.
    if (rank === 0) {
      const at = frame.present(this.order, 0, this.base);
      return [undefined, frame.seek(this.order, at)];
    }
    const left = this.order.seekVisible(rank - 1);
    if (left === undefined)
      throw new EmbeddedInvariantError("sequence: an insert past the visible end");
    const at = frame.presentAfter(this.order, left, this.base);
    return [left, frame.seekAfter(this.order, at, left)];
  }

  /** The items visible ranks `from..from + len` begin and end at. */
  range(from: number, len: number): readonly [Spot, Spot] {
    const first = this.order.seekVisible(from);
    const last = len === 1 ? first : this.order.seekVisible(from + len - 1);
    if (first === undefined || last === undefined)
      throw new EmbeddedInvariantError("sequence: a selection past the visible end");
    return [first, last];
  }

  /** The branch positions of `first` and `last`, ordered. */
  static #ends(frame: Frame, first: Spot, last: Spot): readonly [number, number] {
    const low = frame.branch(first.total);
    const high = frame.branch(last.total);
    return [Math.min(low, high), Math.max(low, high)];
  }

  /**
   * The intervals `first..=last` names here: the visible items between them in the writer's branch
   * that the record knew, split by the visible items it did not. The ends may be tombstones now,
   * which only the branch orders as the record did; the items between them that render are a run
   * of visible ranks, the same in every branch.
   */
  intervals(frame: Frame, first: Spot, last: Spot): Interval[] {
    const one = frame.branch(first.total);
    const other = frame.branch(last.total);
    const low = Math.min(one, other);
    const high = Math.max(one, other);
    const ordered = first.total <= last.total;
    const lower = ordered ? first : last;
    const upper = ordered ? last : first;
    // A branch that is the shared order reads its ranks off the ends' own spots.
    const identity = frame.identity;
    const readLower = identity && lower.run.visible;
    const readUpper = identity && upper.run.visible;
    const from = readLower ? lower.visible : frame.visibleBefore(this.order, low);
    const to = readUpper ? upper.visible + 1 : frame.visibleBefore(this.order, high + 1);
    if (to <= from) return [];
    const start = readLower ? lower.total : this.#visibleAt(from).total;
    const end = (readUpper ? upper.total : this.#visibleAt(to - 1).total) + 1;
    // Each cut's first and end visible rank, in turn.
    const cuts: number[] = [];
    let at = start;
    const base = this.base;
    const writer = this.writer;
    const test = (summary: Summary): boolean => summary.newest > base;
    const hit = (run: Run): boolean =>
      run.visible &&
      !this.order.author(run).equals(writer) &&
      run.placed.seq < FOLD &&
      run.after(base) !== undefined;
    for (;;) {
      const found = this.order.find(at, end, test, hit, false);
      if (found === undefined) break;
      const spot = this.order.seek(found);
      if (spot === undefined)
        throw new EmbeddedInvariantError("sequence: a found item past the order");
      const first = Math.max(spot.run.after(base) ?? 0, spot.offset);
      const begin = found + (first - spot.offset);
      const stop = Math.min(found + (spot.run.len - spot.offset), end);
      if (begin < stop) {
        const visible = spot.visible + (first - spot.offset);
        cuts.push(visible, visible + stop - begin);
      }
      at = stop;
    }
    cuts.push(to, to);
    const out: Interval[] = [];
    let open = from;
    for (let index = 0; index < cuts.length; index += 2) {
      const cut = cuts[index] as number;
      const stop = cuts[index + 1] as number;
      // An interval that starts or ends at a read end takes its id from that end's spot.
      if (cut > open) {
        const low = open === from && readLower ? lower : this.#visibleAt(open);
        const high =
          cut === to && readUpper ? upper : cut - 1 === open ? low : this.#visibleAt(cut - 1);
        out.push({ first: low.id, last: high.id });
      }
      open = stop;
    }
    return out;
  }

  #visibleAt(rank: number): Spot {
    const spot = this.order.seekVisible(rank);
    if (spot === undefined)
      throw new EmbeddedInvariantError("sequence: a visible rank past the order");
    return spot;
  }

  /**
   * The runs between `first` and `last` in the writer's branch that the record knew rendering at
   * its base and that another entry took out since: what its delete names though it is a no-op here
   * (docs/laws/conflicts.md, Branches). Shared positions, a range a run.
   */
  passed(frame: Frame, first: Spot, last: Spot): (readonly [number, number])[] {
    const [low, high] = Resolve.#ends(frame, first, last);
    const base = this.base;
    const writer = this.writer;
    const out: (readonly [number, number])[] = [];
    for (const segment of frame.segments) {
      const len = segment.to - segment.from;
      const segLow = segment.at;
      const segHigh = segment.at + len;
      if (segHigh <= low || segLow > high) continue;
      let at = segment.from + Math.max(low, segLow) - segLow;
      const end = segment.from + Math.min(high + 1, segHigh) - segLow;
      for (;;) {
        const found = this.order.find(
          at,
          end,
          (summary) => summary.removed > base,
          (run) =>
            run.removed > base &&
            (this.order.author(run).equals(writer) ||
              run.placed.seq <= base ||
              run.placed.seq >= FOLD),
          false,
        );
        if (found === undefined) break;
        const spot = this.order.seek(found);
        if (spot === undefined)
          throw new EmbeddedInvariantError("sequence: a found item past the order");
        const rest = spot.run.len - spot.offset;
        const known =
          this.order.author(spot.run).equals(writer) || spot.run.placed.seq >= FOLD
            ? spot.run.len
            : (spot.run.after(base) ?? spot.run.len);
        // The run's items another entry took out since the base, of those it knew.
        const [taken, through] = spot.run.deletedAfter(base) ?? [0, 0];
        const from = Math.max(taken, spot.offset);
        const to = Math.min(through, known);
        if (to > from) {
          const start = found + (from - spot.offset);
          const stop = Math.min(found + (to - spot.offset), end);
          if (stop > start) out.push([start, stop]);
        }
        at = found + Math.min(rest, end - found);
      }
    }
    return out;
  }
}
