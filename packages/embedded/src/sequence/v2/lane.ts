/**
 * One sequence's placements, whatever they place (architecture v2 §3.1, §4.1, §4.3): the order tree
 * with its writers' overrides and FIX 4 marks. A text's scalars and a list's or tree's placements
 * are each placed here the one way, by `FugueMax` on the writer's branch, and a range of them
 * selected the one way, by head intervals; what a placement renders is its container's.
 * `crates/sequence/src/v2/lane.rs` is the same.
 */
import { EmbeddedInvariantError } from "../../lib/error";
import type { Id, Writer } from "../id";
import { Frame, type Override } from "./frame";
import { Integrate, type Placement } from "./integrate";
import type { Order, Spot } from "./order";
import { type Interval, type Range, Resolve } from "./resolve";
import type { Run } from "./run";
import { Lazy } from "./summary";
import type { Tag, Under } from "./tag";
import type { Mark, Placing } from "./text";

/** What a lane works on: a sequence's order, and its writers' overrides and FIX 4 marks. */
export interface Laned {
  order: Order;
  overrides: Override[];
  marks: Mark[];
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
  static indexed(this: void, order: Order): readonly [Override[], Mark[]] {
    const overrides: Override[] = [];
    const marks: Mark[] = [];
    for (const run of order.runs()) {
      const under = run.under;
      if (under !== undefined)
        overrides.push({
          writer: run.author,
          first: run.first,
          under,
          placed: run.placed,
          pin: run.extra?.pin ?? 0,
        });
      for (const [writer, seq] of run.authored)
        marks.push({ writer, seq, first: run.first, last: run.last });
    }
    return [overrides, marks];
  }

  /** What the writers' overrides carry or name, by id key: no purge takes it (FIX 3). */
  static overridden(this: void, overrides: readonly Override[]): Set<string> {
    const out = new Set<string>();
    for (const held of overrides) {
      out.add(held.first.key);
      if (held.under.kind === "after") out.add(held.under.id.key);
    }
    return out;
  }

  constructor(private readonly held: Laned) {}

  /** `placing.writer`'s branch as the record reads it. */
  frame(placing: Placing): Frame {
    const held = this.held;
    return Frame.standing(held.order, placing.writer, held.overrides, placing.pin);
  }

  /** The placement of a run whose origins stand at `left` and `right`, on `frame`: nothing is written. */
  integrate(
    frame: Frame,
    left: Spot | undefined,
    right: Spot | undefined,
    placing: Placing,
  ): Placement {
    return new Integrate(this.held.order, frame, placing.base).place(left, right);
  }

  /**
   * Insert `run` where `placement` puts it, with its owner and its author's override when it is the
   * writer's own, then raise `named` over what it can be read through (§8.3).
   */
  insert(
    placement: Placement,
    run: Run,
    origins: readonly (Id | undefined)[],
    placing: Placing,
  ): Landed {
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
    held.order.insertAfter(placement.cursor, run);
    if (placing.names) this.#name(at, len, placement.rank, origins, under, placing.seq);
    return { at, rank: placement.rank, canon };
  }

  /**
   * Raise `named` to `seq` (§8.3) on what the placement at `at` can be read through: its resolved
   * origins, the tombstones between it and the next visible item, and its override's target. Each
   * is one lazy raise.
   */
  #name(
    at: number,
    len: number,
    rank: number,
    origins: readonly (Id | undefined)[],
    under: Under | undefined,
    seq: number,
  ): void {
    const order = this.held.order;
    const raise = new Lazy(undefined, undefined, seq);
    const gap = at + len;
    const next = order.seekVisible(rank + len)?.total ?? order.total;
    if (next > gap) order.tag(gap, next, raise);
    const named: Id[] = [];
    for (const id of origins) if (id !== undefined) named.push(id);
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
   * (FIX 4), and answers those placements' shared positions.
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
   * Clear `writer`'s overrides and FIX 4 marks its pin `pin` has reached (§3.5): its overrides at
   * or below the floor its branch stands on for that pin (`Frame.floor`).
   */
  expire(writer: Writer, pin: number): number {
    const held = this.held;
    let gone = 0;
    const kept: Override[] = [];
    const floor = Frame.floor(held.overrides, writer, pin);
    for (const override of held.overrides) {
      if (override.writer.equals(writer) && override.placed.seq <= floor) {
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
        gone += 1;
      } else kept.push(override);
    }
    held.overrides = kept;
    const marks: Mark[] = [];
    for (const mark of held.marks) {
      if (mark.writer.equals(writer) && mark.seq <= pin) {
        const low = held.order.locate(mark.first);
        const high = held.order.locate(mark.last);
        if (low !== undefined && high !== undefined)
          held.order.update(low.total, high.total + 1, (run) => {
            if (run.extra !== undefined) {
              const extra = run.held();
              extra.authored = extra.authored.filter(
                ([author, seq]) => !(author.equals(mark.writer) && seq === mark.seq),
              );
            }
            run.settle();
          });
        gone += 1;
      } else marks.push(mark);
    }
    held.marks = marks;
    return gone;
  }

  /**
   * A reclaim (§3.5): the fresh writer `to` takes `from`'s frame. Its overrides and FIX 4 marks
   * become `to`'s, and every run `from` owns is owned by `to`: a moved record's `B` folds `from`'s
   * records placed past its base, which stand on bases of their own, as far back as the writer's
   * first, so no seq bounds the runs it must read as its own. A reclaim is rare, and this walks the
   * order once.
   */
  reattribute(from: Writer, to: Writer): void {
    const held = this.held;
    held.overrides = held.overrides.map((override) =>
      override.writer.equals(from) ? { ...override, writer: to } : override,
    );
    const moved: Mark[] = [];
    held.marks = held.marks.map((mark) => {
      if (!mark.writer.equals(from)) return mark;
      moved.push(mark);
      return { ...mark, writer: to };
    });
    const order = held.order;
    for (const mark of moved) {
      const low = order.locate(mark.first);
      const high = order.locate(mark.last);
      if (low !== undefined && high !== undefined)
        order.update(low.total, high.total + 1, (run) => {
          if (run.extra !== undefined) {
            const extra = run.held();
            extra.authored = extra.authored.map((authored): readonly [Writer, number] =>
              authored[0].equals(from) && authored[1] === mark.seq ? [to, authored[1]] : authored,
            );
          }
        });
    }
    const total = order.total;
    let at = 0;
    for (;;) {
      const found = order.find(
        at,
        total,
        () => true,
        (run) => run.author.equals(from),
        false,
      );
      if (found === undefined) break;
      const spot = order.seek(found);
      if (spot === undefined)
        throw new EmbeddedInvariantError("sequence: a found run past the order");
      const end = found + spot.run.len - spot.offset;
      order.update(found, end, (run) => {
        if (run.first.writer.equals(to)) {
          if (run.extra !== undefined) run.held().owner = undefined;
        } else run.held().owner = to;
        run.settle();
      });
      at = end;
    }
  }
}
