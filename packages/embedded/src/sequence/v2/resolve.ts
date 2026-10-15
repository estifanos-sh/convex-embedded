/**
 * Positions on `B` to identities, and a framed range back to the identities it names (architecture
 * v2 §2.1, D12). A range is two ids and the frame it is read in: exactly the items visible in its
 * record's `B` between them. At the head, or on a later `B`, it names the items between them that
 * the record knew and that still render, split into maximal intervals by the items it did not know
 * (concurrent ones, which a delete leaves and a mark does not cover). The branches show one visible
 * order, so the shared order answers. `crates/sequence/src/v2/resolve.rs` is the same.
 */
import { EmbeddedInvariantError } from "../../lib/error";
import type { Id, Writer } from "../id";
import type { Frame } from "./frame";
import { FOLD } from "./integrate";
import type { Order, Spot } from "./order";
import type { Nodes } from "./store";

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
    readonly nodes: Nodes,
    readonly writer: Writer,
    readonly base: number,
  ) {}

  #spot(id: Id): Spot {
    const spot = this.order.locate(this.nodes, id);
    if (spot === undefined)
      throw new EmbeddedInvariantError("sequence: a range end the order does not hold");
    return spot;
  }

  /**
   * The origins of an insert at visible rank `rank` on `frame`: the visible item before it, and the
   * item after that in the branch, tombstones included, that the base holds.
   */
  gap(frame: Frame, rank: number): readonly [Id | undefined, Id | undefined] {
    let left: Id | undefined;
    let from = 0;
    if (rank > 0) {
      const spot = this.order.seekVisible(this.nodes, rank - 1);
      if (spot === undefined)
        throw new EmbeddedInvariantError("sequence: an insert past the visible end");
      left = spot.id;
      from = frame.branch(spot.total) + 1;
    }
    const at = frame.present(this.order, this.nodes, from, this.base);
    return [left, frame.seek(this.order, this.nodes, at)?.id];
  }

  /** The identities that visible ranks `from..from + len` name. */
  range(from: number, len: number): readonly [Id, Id] {
    const first = this.order.seekVisible(this.nodes, from);
    const last = this.order.seekVisible(this.nodes, from + len - 1);
    if (first === undefined || last === undefined)
      throw new EmbeddedInvariantError("sequence: a selection past the visible end");
    return [first.id, last.id];
  }

  /** The branch positions of `first` and `last`, ordered. */
  #ends(frame: Frame, first: Id, last: Id): readonly [number, number] {
    const low = frame.branch(this.#spot(first).total);
    const high = frame.branch(this.#spot(last).total);
    return [Math.min(low, high), Math.max(low, high)];
  }

  /**
   * The intervals `first..=last` names here: the visible items between them in the writer's branch
   * that the record knew, split by the visible items it did not. The ends may be tombstones now,
   * which only the branch orders as the record did; the items between them that render are a run
   * of visible ranks, the same in every branch.
   */
  intervals(frame: Frame, first: Id, last: Id): Interval[] {
    const [low, high] = this.#ends(frame, first, last);
    const from = frame.visibleBefore(this.order, this.nodes, low);
    const to = frame.visibleBefore(this.order, this.nodes, high + 1);
    if (to <= from) return [];
    const head = this.order.seekVisible(this.nodes, from);
    const tail = this.order.seekVisible(this.nodes, to - 1);
    if (head === undefined || tail === undefined)
      throw new EmbeddedInvariantError("sequence: a visible rank past the order");
    const start = head.total;
    const end = tail.total + 1;
    const cuts: (readonly [number, number])[] = [];
    let at = start;
    const base = this.base;
    const writer = this.writer;
    for (;;) {
      const found = this.order.find(
        this.nodes,
        at,
        end,
        (summary) => summary.newest > base,
        (run) =>
          run.visible &&
          !run.author.equals(writer) &&
          run.placed.seq < FOLD &&
          run.after(base) !== undefined,
        false,
      );
      if (found === undefined) break;
      const spot = this.order.seek(this.nodes, found);
      if (spot === undefined)
        throw new EmbeddedInvariantError("sequence: a found item past the order");
      const first = Math.max(spot.run.after(base) ?? 0, spot.offset);
      const begin = found + (first - spot.offset);
      const stop = Math.min(found + (spot.run.len - spot.offset), end);
      if (begin < stop) {
        const visible = spot.visible + (first - spot.offset);
        cuts.push([visible, visible + stop - begin]);
      }
      at = stop;
    }
    cuts.push([to, to]);
    const out: Interval[] = [];
    let open = from;
    for (const [cut, stop] of cuts) {
      if (cut > open) out.push(this.#interval(open, cut));
      open = stop;
    }
    return out;
  }

  #interval(from: number, to: number): Interval {
    const [first, last] = this.range(from, to - from);
    return { first, last };
  }

  /**
   * The runs between `first` and `last` in the writer's branch that the record knew rendering at its
   * base and that another entry took out since: what its delete names though it is a no-op here
   * (FIX 4). Shared positions, a range a run.
   */
  passed(frame: Frame, first: Id, last: Id): (readonly [number, number])[] {
    const [low, high] = this.#ends(frame, first, last);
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
          this.nodes,
          at,
          end,
          (summary) => summary.removed > base,
          (run) =>
            run.deleted !== undefined &&
            run.deleted.seq > base &&
            (run.author.equals(writer) || run.placed.seq <= base || run.placed.seq >= FOLD),
          false,
        );
        if (found === undefined) break;
        const spot = this.order.seek(this.nodes, found);
        if (spot === undefined)
          throw new EmbeddedInvariantError("sequence: a found item past the order");
        const rest = spot.run.len - spot.offset;
        const known =
          spot.run.author.equals(writer) || spot.run.placed.seq >= FOLD
            ? rest
            : Math.max((spot.run.after(base) ?? spot.run.len) - spot.offset, 0);
        const count = Math.min(known, end - found);
        if (count > 0) out.push([found, found + count]);
        at = found + Math.min(rest, end - found);
      }
    }
    return out;
  }
}
