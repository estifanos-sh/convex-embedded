/**
 * One sequence's placements, whatever they place ({@link Conflicts}): the order tree with its
 * writers' overrides and own-authored-delete marks. A text's scalars and a list's or tree's
 * placements are each placed here the one way, by `integrate` on the writer's branch, and a range
 * of them selected the one way, by head intervals; what a placement renders is its container's.
 * `crates/sequence/src/v2/lane.rs` is the same.
 */
import { EmbeddedInvariantError } from "../../lib/error";
import type { Id, Writer } from "../id";
import { Frame, type Override } from "./frame";
import { Held, MARK, OVERRIDE } from "./held";
import { FOLD, Integrate, type Placement } from "./integrate";
import type { Order, Spot } from "./order";
import { type Interval, type Range, Resolve } from "./resolve";
import type { Run } from "./run";
import { Lazy } from "./summary";
import type { Tag, Under } from "./tag";
import type { Mark, Placing } from "./text";
import type { Purge } from "../../../../../docs/spec/fields/drops.yaml";
import type { Frame as FrameLaw } from "../../../../../docs/spec/sync/reclaim.yaml";
import type { Branches, Conflicts } from "../../../../../docs/spec/fields/conflicts.yaml";

/**
 * What a lane works on: a sequence's order, and its writers' overrides and own-authored-delete
 * marks.
 */
export interface Laned {
  order: Order;
  overrides: Held<Override>;
  marks: Held<Mark>;
}

/**
 * A selection's head intervals, and the shared positions of what it named that another entry took
 * out since its base.
 */
export type Selection = readonly [Interval[], (readonly [number, number])[]];

/** Where a run landed: its order position, the visible rank of its first item, and its shared left. */
export interface Landed {
  readonly at: number;
  readonly rank: number;
  readonly canon: Id | undefined;
}

const same = (a: Id | undefined, b: Id | undefined): boolean =>
  a === undefined ? b === undefined : a.equals(b);

export class Lane {
  /**
   * The overrides and own-authored-delete marks an order's runs carry, which a container opened
   * from its pages indexes for its frames and its expiry.
   */
  static indexed(this: void, order: Order): readonly [Held<Override>, Held<Mark>] {
    const overrides: Override[] = [];
    const marks: Mark[] = [];
    for (const run of order.runs()) {
      const under = run.under;
      if (under !== undefined)
        overrides.push({
          writer: order.author(run),
          first: run.first,
          under,
          placed: run.placed,
          pin: run.extra?.pin ?? 0,
        });
      for (const [writer, seq] of run.authored)
        marks.push({ writer: order.aliases.of(writer), seq, first: run.first, last: run.last });
    }
    return [new Held(OVERRIDE, overrides), new Held(MARK, marks)];
  }

  constructor(private readonly held: Laned) {}

  /** `placing.writer`'s branch as the record reads it. */
  frame(placing: Placing): Frame {
    const held = this.held;
    return Frame.standing(held.order, placing.writer, held.overrides, placing.pin);
  }

  /** The placement of a run whose left origin stands at `left`, on `frame`: nothing is written. */
  integrate(frame: Frame, left: Spot | undefined, placing: Placing): Placement {
    return new Integrate(this.held.order, frame, placing.base).place(left);
  }

  /**
   * Insert `run` where `placement` puts it, with its owner and its author's override when it is the
   * writer's own, then raise `named` over what it can be read through ({@link Purge}).
   */
  insert(placement: Placement, run: Run, origin: Id | undefined, placing: Placing): Landed {
    const held = this.held;
    const canon = placement.cursor?.id;
    const first = run.first;
    const tag = run.placed;
    if (placing.own && !first.writer.equals(placing.writer)) run.held().owner = placing.writer;
    if (placing.own && !same(placement.pred, canon)) {
      const under: Under =
        placement.pred === undefined ? { kind: "start" } : { kind: "after", id: placement.pred };
      const extra = run.held();
      extra.under = under;
      extra.pin = placing.pin;
      held.overrides.push({ writer: placing.writer, first, under, placed: tag, pin: placing.pin });
    }
    const under = run.under;
    const len = run.len;
    const at = placement.cursor === undefined ? 0 : placement.cursor.total + 1;
    const owned = tag.seq < FOLD && held.order.author(run).equals(placing.writer);
    held.order.insertAfter(placement.cursor, run);
    // A writer's records are placed in the order it authored them, on bases that never fall, so
    // what it placed at or below this record's base no later record of it reads as its own.
    if (owned) {
      held.order.own.take(placing.writer, placing.base);
      held.order.own.push({ writer: placing.writer, seq: tag.seq, first, len });
    }
    if (placing.names) this.#name(at, len, placement.rank, origin, under, placing.seq);
    return { at, rank: placement.rank, canon };
  }

  /**
   * Raise `named` to `seq` ({@link Purge}) on what the placement at `at` can be read
   * through: its left origin, the tombstones between it and the next visible item, and its
   * override's target. Each is one lazy raise.
   */
  #name(
    at: number,
    len: number,
    rank: number,
    origin: Id | undefined,
    under: Under | undefined,
    seq: number,
  ): void {
    const order = this.held.order;
    const raise = new Lazy(undefined, undefined, seq);
    const gap = at + len;
    const next = order.seekVisible(rank + len)?.total ?? order.total;
    if (next > gap) order.tag(gap, next, raise);
    const named: Id[] = [];
    if (origin !== undefined) named.push(origin);
    if (under?.kind === "after") named.push(under.id);
    for (const id of named) {
      const spot = order.locate(id);
      if (spot !== undefined) order.tag(spot.total, spot.total + 1, raise);
    }
  }

  /** Where `first` and `last` stand. */
  static ends(this: void, order: Order, first: Id, last: Id): readonly [Spot, Spot] {
    const low = order.locate(first);
    const high = order.locate(last);
    if (low === undefined || high === undefined)
      throw new EmbeddedInvariantError("sequence: a selection of an id the order does not hold");
    return [low, high];
  }

  /** The visible ranks an interval from `low` through `high` renders at. */
  static ranks(this: void, low: Spot, high: Spot): readonly [number, number] {
    const from = low.visible;
    const to = high.visible + (high.run.visible ? 1 : 0);
    if (!low.run.visible || !high.run.visible || to <= from)
      throw new EmbeddedInvariantError("sequence: a selection interval whose ends do not render");
    return [from, to];
  }

  /**
   * A selection's range, its ends standing at `ends`, expanded into the intervals it takes here;
   * the writer's own selection also marks what it names that another entry took out since its base
   * ({@link Branches}), and answers those placements' shared positions.
   */
  select(range: Range, ends: readonly [Spot, Spot], placing: Placing): Selection {
    const held = this.held;
    const frame = this.frame(placing);
    const resolve = new Resolve(held.order, placing.writer, placing.base);
    const passed = placing.own ? resolve.passed(frame, ends[0], ends[1]) : [];
    const intervals = resolve.intervals(frame, ends[0], ends[1]);
    if (passed.length > 0) {
      const writer = placing.writer;
      const seq = placing.seq;
      for (const [from, to] of passed)
        held.order.update(from, to, (run) => {
          const extra = run.held();
          extra.authored = [...extra.authored, [writer, seq]];
        });
      held.marks.push({ writer, seq, first: range.first, last: range.last });
    }
    return [intervals, passed];
  }

  /** Take the placements from `low` through `high` out under `tag`: a delete, or a retraction. */
  take(low: Spot, high: Spot, tag: Tag, retract: boolean): void {
    this.held.order.tag(
      low.total,
      high.total + 1,
      retract ? new Lazy(undefined, tag) : new Lazy(tag),
    );
  }

  /**
   * Clear `writer`'s overrides, own-authored-delete marks and own runs (`Order.own`) its pin `pin`
   * has reached: its overrides at or below the floor its branch stands on for that pin
   * (`Frame.floor`).
   */
  expire(writer: Writer, pin: number): number {
    const held = this.held;
    const floor = Frame.floor(held.overrides, writer, pin);
    const overrides = held.overrides.take(writer, floor);
    for (const override of overrides) {
      const spot = held.order.locate(override.first);
      if (spot !== undefined)
        held.order.update(spot.total, spot.total + 1, (run) => {
          if (run.extra !== undefined) {
            const extra = run.held();
            extra.under = undefined;
            extra.pin = 0;
          }
          run.settle();
        });
    }
    const marks = held.marks.take(writer, pin);
    for (const mark of marks) {
      const low = held.order.locate(mark.first);
      const high = held.order.locate(mark.last);
      if (low !== undefined && high !== undefined)
        held.order.update(low.total, high.total + 1, (run) => {
          if (run.extra !== undefined) {
            const extra = run.held();
            extra.authored = extra.authored.filter(
              ([author, seq]) =>
                !(held.order.aliases.of(author).equals(mark.writer) && seq === mark.seq),
            );
          }
          run.settle();
        });
    }
    const own = held.order.own.take(writer, pin);
    return overrides.length + marks.length + own.length;
  }

  /**
   * A reclaim ({@link FrameLaw}): the fresh writer `to` takes `from`'s frame. Its overrides
   * and own-authored-delete marks become `to`'s, and the order reads every run and authored
   * placement of `from` as `to`'s through its aliases (`Order.author`), so nothing in the order is
   * rewritten: the cost is the overrides and marks held.
   */
  reclaim(from: Writer, to: Writer): void {
    const held = this.held;
    if (held.order.aliases.of(from).equals(to)) return;
    held.overrides.rename(from, to);
    held.marks.rename(from, to);
    held.order.own.rename(from, to);
    held.order.aliases = held.order.aliases.add(from, to);
  }
}
