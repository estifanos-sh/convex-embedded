/**
 * A writer's branch (docs/laws/conflicts.md, Branches): the shared order with that writer's
 * unexpired overrides applied. An overridden run is the root of its shared subtree, and its
 * author's branch holds that subtree as the newest child of its `under`, right after it: every
 * other child `under` has was placed before it, since `under` was a tombstone when the run was
 * placed and tombstones take no canonical children. So the branch is the shared order cut into a
 * few segments, each a shared interval at a depth offset, and every branch read is the order's own
 * read per segment. A writer with no overrides reads the shared order as it is.
 *
 * An override was placed on its record's branch: the writer's overrides placed past that record's
 * floor, its `pin`. So a branch stands on the lowest floor among the overrides it holds
 * (`Frame.floor`), as the full branch replays from the lowest base its records' chain reaches:
 * holding one override without those its run was placed among would carry the run past visible
 * items, which a list's moves and retractions put there, and the branch would show another
 * visible order than the shared one. `crates/sequence/src/v2/frame.rs` is the same.
 */
import { EmbeddedInvariantError } from "../../lib/error";
import type { Id, Writer } from "../id";
import { Integrate } from "./integrate";
import type { Order, Spot } from "./order";
import type { Run } from "./run";
import type { Summary } from "./summary";
import { DEEPEST } from "./summary";
import type { Held } from "./held";
import { Tag, type Under } from "./tag";

/**
 * One override, as the container's index holds it: its writer, its run's first item, where its
 * branch holds the run, when the run was placed, and the floor of the record that placed it.
 */
export interface Override {
  readonly writer: Writer;
  readonly first: Id;
  readonly under: Under;
  readonly placed: Tag;
  readonly pin: number;
}

/** A shared interval at its branch position, its depths shifted by `shift`. */
export interface Segment {
  readonly from: number;
  readonly to: number;
  readonly at: number;
  readonly shift: number;
}

interface Block {
  readonly start: number;
  readonly end: number;
  readonly depth: number;
  readonly placed: Tag;
}

/** A shared position (`-1` the container's start), the depth there, and the block spliced after it. */
type Placement = readonly [number, number, number];

type Event =
  /** A block starts here; the walk passes over it. */
  | { readonly kind: "start"; readonly block: number }
  /** Blocks spliced after the item here, newest first. */
  | { readonly kind: "splice" };

/** The first index of `list` whose element `before` no longer holds of. */
function partition<T>(list: readonly T[], before: (held: T) => boolean): number {
  let low = 0;
  let high = list.length;
  while (low < high) {
    const middle = (low + high) >>> 1;
    const held = list[middle];
    if (held !== undefined && before(held)) low = middle + 1;
    else high = middle;
  }
  return low;
}

/** The one segment of a branch that is the shared order. */
const FIRST: readonly number[] = [0];

export class Frame {
  /** The visible items before each segment, in branch order: counted the first time a rank is read. */
  #visible: number[] | undefined;

  private constructor(
    readonly writer: Writer,
    readonly total: number,
    /** In branch order. */
    readonly segments: readonly Segment[],
    /** Indexes into `segments`, by shared position. */
    private readonly shared: readonly number[],
  ) {}

  /** `writer`'s branch of `order`, from the container's overrides. */
  static of(order: Order, writer: Writer, overrides: Held<Override>): Frame {
    return Frame.standing(order, writer, overrides, 0);
  }

  /**
   * The floor `writer`'s branch stands on for a record of floor `pin`: lowered to the floor of
   * every override it holds, until it holds none placed on a lower one.
   */
  static floor(this: void, overrides: Held<Override>, writer: Writer, pin: number): number {
    return overrides.floor(writer, pin);
  }

  /**
   * `writer`'s branch as a record of floor `pin` reads it: with the writer's overrides placed past
   * the floor alone (`Placing.pin`).
   */
  static standing(
    order: Order,
    writer: Writer,
    overrides: Held<Override>,
    standing: number,
  ): Frame {
    const pin = Frame.floor(overrides, writer, standing);
    const total = order.total;
    const own = overrides.after(writer, pin);
    if (own.length === 0) return Frame.shared(writer, total);
    const blocks: Block[] = [];
    const unders: Placement[] = [];
    for (const held of own) {
      const spot = order.locate(held.first);
      if (spot === undefined)
        throw new EmbeddedInvariantError("sequence: an override of a run the order does not hold");
      const end = order.end(spot);
      let at = -1;
      let depth = -1;
      if (held.under.kind === "after") {
        const under = order.locate(held.under.id);
        if (under === undefined)
          throw new EmbeddedInvariantError(
            "sequence: an override under a placement the order does not hold",
          );
        at = under.total;
        depth = under.depth;
      }
      unders.push([at, depth, blocks.length]);
      blocks.push({ start: spot.total, end, depth: spot.depth, placed: held.placed });
    }
    const placed = (index: number): Tag => blocks[index]?.placed ?? new Tag(0, 0);
    unders.sort((a, b) => a[0] - b[0] || Tag.compare(placed(b[2]), placed(a[2])));
    const events: (readonly [number, Event])[] = [];
    blocks.forEach((block, index) => events.push([block.start, { kind: "start", block: index }]));
    let index = 0;
    while (index < unders.length) {
      const at = unders[index]?.[0] ?? 0;
      events.push([at, { kind: "splice" }]);
      while (index < unders.length && unders[index]?.[0] === at) index += 1;
    }
    events.sort((a, b) => a[0] - b[0]);
    const walk = new Walk(blocks, unders, events);
    walk.splices(-1, -1);
    walk.emit(0, total, 0, undefined);
    const segments = walk.segments;
    const shared = segments.map((_, at) => at);
    shared.sort((a, b) => (segments[a]?.from ?? 0) - (segments[b]?.from ?? 0));
    return new Frame(writer, total, segments, shared);
  }

  /** The shared order as a branch with no overrides. */
  static shared(writer: Writer, total: number): Frame {
    return new Frame(writer, total, [{ from: 0, to: total, at: 0, shift: 0 }], FIRST);
  }

  /** Whether the branch is the shared order itself: no override of its writer stands. */
  get identity(): boolean {
    const [segment, ...rest] = this.segments;
    return (
      segment !== undefined &&
      rest.length === 0 &&
      segment.from === 0 &&
      segment.at === 0 &&
      segment.shift === 0
    );
  }

  #byShared(position: number): Segment | undefined {
    const shared = this.shared;
    let index = 0;
    let high = shared.length;
    while (index < high) {
      const middle = (index + high) >>> 1;
      if ((this.segments[shared[middle] ?? 0]?.from ?? 0) <= position) index = middle + 1;
      else high = middle;
    }
    if (index === 0) return undefined;
    const segment = this.segments[this.shared[index - 1] ?? 0];
    return segment !== undefined && position < segment.to ? segment : undefined;
  }

  #byBranch(position: number): number | undefined {
    const segments = this.segments;
    let index = 0;
    let high = segments.length;
    while (index < high) {
      const middle = (index + high) >>> 1;
      if ((segments[middle]?.at ?? 0) <= position) index = middle + 1;
      else high = middle;
    }
    if (index === 0) return undefined;
    const segment = this.segments[index - 1];
    return segment !== undefined && position < segment.at + (segment.to - segment.from)
      ? index - 1
      : undefined;
  }

  /** The branch position of shared position `position`. */
  branch(position: number): number {
    const segment = this.#byShared(position);
    return segment === undefined ? this.total : segment.at + position - segment.from;
  }

  /** The shared position of branch position `position`. */
  unbranch(position: number): number {
    const index = this.#byBranch(position);
    const segment = index === undefined ? undefined : this.segments[index];
    return segment === undefined ? this.total : segment.from + position - segment.at;
  }

  /** The item at branch position `position`, its depth that of the branch. */
  seek(order: Order, position: number): Spot | undefined {
    const index = this.#byBranch(position);
    const segment = index === undefined ? undefined : this.segments[index];
    if (segment === undefined) return undefined;
    return order.seek(segment.from + position - segment.at)?.shift(segment.shift);
  }

  /**
   * The first branch position at or after `from` whose run `hit` accepts, by the order's descent
   * over each segment from there.
   */
  #first(
    from: number,
    search: (start: number, end: number, shift: number) => number | undefined,
  ): number {
    let index = this.#byBranch(from);
    if (index === undefined) return this.total;
    const head = this.segments[index];
    if (head === undefined) return this.total;
    let start = head.from + from - head.at;
    for (;;) {
      const segment = this.segments[index];
      if (segment === undefined) return this.total;
      const found = search(start, segment.to, segment.shift);
      if (found !== undefined) return segment.at + found - segment.from;
      index += 1;
      const next = this.segments[index];
      if (next === undefined) return this.total;
      start = next.from;
    }
  }

  /** The branch position where the segment holding `position` ends. */
  span(position: number): number {
    const index = this.#byBranch(position);
    const segment = index === undefined ? undefined : this.segments[index];
    return segment === undefined ? this.total : segment.at + (segment.to - segment.from);
  }

  /** A right origin's read-through past drops (docs/laws/retention.md), in branch order. */
  undropped(order: Order, from: number): number {
    return this.#first(from, (start, end) =>
      order.find(
        start,
        end,
        (summary) => summary.undropped > 0,
        (run) => run.dropped === undefined,
        false,
      ),
    );
  }

  /**
   * The first branch position at or after `from` that a record at `base` holds: one no drop at or
   * before `base` took out.
   */
  present(order: Order, from: number, base: number): number {
    return this.#first(from, (start, end) =>
      order.find(
        start,
        end,
        (summary) => summary.undropped > 0 || !Integrate.absent(summary.dropped, base),
        (run) => !Integrate.absent(run.dropped, base),
        false,
      ),
    );
  }

  /**
   * `present` from the item after `left` in the branch: the search starts at `left`'s cursor where
   * the branch continues it in the shared order.
   */
  presentAfter(order: Order, left: Spot, base: number): number {
    const test = (summary: Summary): boolean =>
      summary.undropped > 0 || !Integrate.absent(summary.dropped, base);
    const hit = (run: Run): boolean => !Integrate.absent(run.dropped, base);
    let cursor: Spot | undefined = left;
    return this.#first(this.branch(left.total) + 1, (start, end) => {
      const held = cursor;
      cursor = undefined;
      return held !== undefined && held.total + 1 === start
        ? order.findFrom(held, end, test, hit)
        : order.find(start, end, test, hit, false);
    });
  }

  /** `seek` of a branch position past `left`, read off `left`'s cursor where it can be. */
  seekAfter(order: Order, position: number, left: Spot): Spot | undefined {
    const index = this.#byBranch(position);
    const segment = index === undefined ? undefined : this.segments[index];
    if (segment === undefined) return undefined;
    const shared = segment.from + position - segment.at;
    const spot = shared > left.total ? order.seekFrom(left, shared) : order.seek(shared);
    return spot?.shift(segment.shift);
  }

  /**
   * The end of the branch subtree of the item at branch position `from`, at branch depth `depth`:
   * the first item after it no deeper.
   */
  end(order: Order, from: number, depth: number): number {
    if (from + 1 >= this.total) return this.total;
    return this.#first(from + 1, (start, end, shift) => {
      const limit = depth - shift;
      if (limit < 0 || limit > DEEPEST) return undefined;
      const spot = order.seek(start);
      if (spot !== undefined && spot.offset > 0) {
        if (spot.depth <= limit) return start;
        return order.find(
          start + 1,
          end,
          (summary) => summary.depth <= limit,
          (run) => run.depth <= limit,
          true,
        );
      }
      return order.find(
        start,
        end,
        (summary) => summary.depth <= limit,
        (run) => run.depth <= limit,
        true,
      );
    });
  }

  /**
   * Visible items before branch position `position`: those of the segments laid out before it. An
   * override moves its run's items, visible ones included, so a branch's count can part from the
   * shared order's.
   */
  visibleBefore(order: Order, position: number): number {
    const segments = this.segments;
    let index = 0;
    let high = segments.length;
    while (index < high) {
      const middle = (index + high) >>> 1;
      if ((segments[middle]?.at ?? 0) < position) index = middle + 1;
      else high = middle;
    }
    const segment = segments[index - 1];
    if (segment === undefined) return 0;
    if (this.#visible === undefined) {
      const visible: number[] = [];
      let out = 0;
      for (const each of segments) {
        visible.push(out);
        out += Frame.#counted(order, each, each.to);
      }
      this.#visible = visible;
    }
    const to = segment.from + Math.min(position - segment.at, segment.to - segment.from);
    return (this.#visible[index - 1] ?? 0) + Frame.#counted(order, segment, to);
  }

  /** The visible items of `segment` before shared position `to`. */
  static #counted(order: Order, segment: Segment, to: number): number {
    const from = segment.from === 0 ? 0 : order.visibleBefore(segment.from);
    return order.visibleBefore(to) - from;
  }
}

/**
 * The walk that lays the branch out: the shared order, each block passed over where it starts and
 * emitted, recursively, right after its `under`.
 */
class Walk {
  readonly segments: Segment[] = [];
  #at = 0;

  constructor(
    private readonly blocks: readonly Block[],
    private readonly unders: readonly Placement[],
    private readonly events: readonly (readonly [number, Event])[],
  ) {}

  #push(from: number, to: number, shift: number): void {
    if (from < to) {
      this.segments.push({ from, to, at: this.#at, shift });
      this.#at += to - from;
    }
  }

  /** The blocks under the item at shared position `at`, its branch depth `depth`. */
  splices(at: number, depth: number): void {
    let index = partition(this.unders, (under) => under[0] < at);
    for (;;) {
      const under = this.unders[index];
      if (under === undefined || under[0] !== at) return;
      const block = this.blocks[under[2]];
      if (block !== undefined) this.emit(block.start, block.end, depth + 1 - block.depth, under[2]);
      index += 1;
    }
  }

  /**
   * Lay out shared `from..to` at `shift`, `own` being the block it is, whose start the walk does
   * not pass over.
   */
  emit(from: number, to: number, shift: number, own: number | undefined): void {
    let position = from;
    let index = partition(this.events, (event) => event[0] < from);
    for (;;) {
      const held = this.events[index];
      if (held === undefined || held[0] >= to) break;
      const [at, event] = held;
      if (event.kind === "start" && event.block === own) index += 1;
      else if (event.kind === "start") {
        const block = this.blocks[event.block];
        if (block === undefined) break;
        this.#push(position, block.start, shift);
        position = block.end;
        index = partition(this.events, (next) => next[0] < block.end);
      } else {
        const after = Math.max(at, 0) + 1;
        this.#push(position, after, shift);
        position = after;
        this.splices(at, this.#depth(at, shift));
        index += 1;
      }
    }
    this.#push(position, to, shift);
  }

  #depth(at: number, shift: number): number {
    const first = partition(this.unders, (under) => under[0] < at);
    return (this.unders[first]?.[1] ?? 0) + shift;
  }
}
