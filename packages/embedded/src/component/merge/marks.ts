import type { MergeScalar, Priority } from "../../merge/model";
import { comparePriority, compareText } from "../../merge/priority";
import type { Order, Unit } from "./order";
import { Finding } from "./tree";
import { decodeScalarText, encodeScalarText, idText, scalarInsertion } from "../../merge/frame.js";
import { ByteReader } from "../../merge/bytes";
import { concat } from "../../merge/identity";
import { Refusal } from "../../merge/refusal";

/** One end of a window: an anchor scalar it holds or stops beside, or the text's edge (`null`). */
type Bound = readonly [anchor: string | null, inclusive: boolean];

/** The scalars a mark names, how its ends stick, and how it renders, as a values entry holds it. */
export interface Placed {
  readonly id: string;
  readonly priority: Priority;
  readonly key: string;
  /** What the mark assigns; `undefined` for a retraction, which renders nothing and wins alike. */
  readonly value: MergeScalar | undefined;
  readonly scalars: ReadonlySet<string>;
  readonly window: Window;
}

/** A mark rendered on one scalar: the key it holds and the value it assigns there. */
export interface Rendered {
  readonly item: string;
  readonly key: string;
  readonly value: MergeScalar;
}

/** Bytes of a scalar id. */
const SCALAR = 28;

/** A scalar as the insertion that wrote it. */
const insertionOf = scalarInsertion;

/**
 * A mark's window as its author held the text, frozen when the mark is folded, as `State` reads
 * its run: a mark whose named run skips a scalar its author held covers nothing; one naming no
 * scalar its author held covers only what it names; any other covers what it names and, between
 * its ends, every scalar whose insertion its author had not seen. A fixed end holds the named
 * scalar furthest out, and an expanding one stops beside the scalar its author held next to it, or
 * at the text's edge, so a later insertion there falls inside. Scalars never reorder, so the
 * window holds as the text changes. A scalar between the ends whose insertion the author had seen
 * is one it did not hold, so its author saw it retracted and it never renders: every scalar the
 * window renders on is one it covers.
 */
export class Window {
  private constructor(
    readonly kind: "skip" | "named" | "span",
    readonly start: Bound = [null, false],
    readonly end: Bound = [null, false],
  ) {}

  static readonly skip = new Window("skip");
  static readonly named = new Window("named");

  /**
   * The window as bytes, as a state image carries it (`crates/merge/src/image.rs`): `1` skip, `2`
   * named, or `3` and its two ends, each `0` for the text's edge or `1` (beside) or `2` (holding)
   * and its scalar's bytes.
   */
  encode(): Uint8Array {
    if (this.kind === "skip") return Uint8Array.of(0x01);
    if (this.kind === "named") return Uint8Array.of(0x02);
    return concat(Uint8Array.of(0x03), Window.#bound(this.start), Window.#bound(this.end));
  }

  static #bound(this: void, [anchor, inclusive]: Bound): Uint8Array {
    if (anchor === null) return Uint8Array.of(0x00);
    const scalar = decodeScalarText(anchor);
    if (scalar === undefined) throw new Finding(`arena mark anchor ${idText(anchor)} is malformed`);
    return concat(Uint8Array.of(inclusive ? 0x02 : 0x01), scalar);
  }

  static decode(this: void, bytes: Uint8Array): Window {
    const reader = new ByteReader(bytes);
    const bound = (): Bound => {
      const end = reader.byte();
      if (end === 0x00) return [null, false];
      if (end !== 0x01 && end !== 0x02) throw new Finding("arena mark window is malformed");
      return [encodeScalarText(reader.take(SCALAR)), end === 0x02];
    };
    try {
      const kind = reader.byte();
      const window =
        kind === 0x01
          ? Window.skip
          : kind === 0x02
            ? Window.named
            : kind === 0x03
              ? new Window("span", bound(), bound())
              : undefined;
      if (window !== undefined && reader.rest.length === 0) return window;
    } catch (error) {
      if (!(error instanceof Refusal)) throw error;
    }
    throw new Finding("arena mark window is malformed");
  }

  /**
   * The window of a mark naming `scalars` of the text `container` with these `ends`, as its
   * author held the text, read off `order` as it stands where the mark is placed: `knows` is
   * whether the author had seen an operation, its own group's earlier ones included. An author
   * whose context is everything placed before it (`whole`) held exactly what renders there, so its
   * ends are read by rank; any other is walked from its named run outward to what it held.
   */
  static async freeze(
    order: Order,
    container: string,
    scalars: readonly string[],
    ends: { readonly start: string; readonly end: string },
    knows: (operation: string) => boolean,
    whole: boolean,
  ): Promise<Window> {
    const named = new Set(scalars);
    let first: { rank: number; scalar: string } | undefined;
    let last: { rank: number; scalar: string } | undefined;
    for (const scalar of named) {
      if (!knows(insertionOf(scalar))) continue;
      const rank = await order.rank(container, scalar);
      if (rank === undefined) continue;
      if (first === undefined || rank < first.rank) first = { rank, scalar };
      if (last === undefined || rank > last.rank) last = { rank, scalar };
    }
    if (first === undefined || last === undefined) return Window.named;
    const neighbours = whole
      ? await Window.#rendered(order, container, named, first.rank, last.rank)
      : await Window.#walked(order, container, named, first.rank, last.rank, knows);
    if (neighbours === undefined) return Window.skip;
    return new Window(
      "span",
      ends.start === "fixed" ? [first.scalar, true] : [neighbours.before, false],
      ends.end === "fixed" ? [last.scalar, true] : [neighbours.after, false],
    );
  }

  /**
   * The rendered scalars beside the run `[first, last]` when the author held what renders:
   * `undefined` when the run renders a scalar it does not name, which it skips.
   */
  static async #rendered(
    order: Order,
    container: string,
    named: ReadonlySet<string>,
    first: number,
    last: number,
  ): Promise<{ before: string | null; after: string | null } | undefined> {
    const from = await order.shownBefore(container, first);
    const to = await order.shownBefore(container, last + 1);
    let shown = 0;
    for (const scalar of named) {
      const rank = await order.rank(container, scalar);
      if (rank === undefined || rank < first || rank > last) continue;
      if (
        (await order.shownBefore(container, rank + 1)) > (await order.shownBefore(container, rank))
      )
        shown += 1;
    }
    if (to - from > shown) return undefined;
    const length = await order.length(container);
    const [before] = from === 0 ? [] : await order.scalars(container, from - 1, 1);
    const [after] = to >= length ? [] : await order.scalars(container, to, 1);
    return { before: before ?? null, after: after ?? null };
  }

  /**
   * The scalars beside the run `[first, last]` its author held, walked outward unit by unit:
   * `undefined` when the run passes a scalar the author held without naming it.
   */
  static async #walked(
    order: Order,
    container: string,
    named: ReadonlySet<string>,
    first: number,
    last: number,
    knows: (operation: string) => boolean,
  ): Promise<{ before: string | null; after: string | null } | undefined> {
    const held = (unit: Unit) =>
      knows(unit.op) && !(unit.retractions ?? []).some((retraction) => knows(retraction));
    const inside = await order.units(container, first, last + 1);
    if (inside.some((unit) => held(unit) && !named.has(unit.scalar))) return undefined;
    const total = await order.total(container);
    let before: string | null = null;
    for (let to = first, step = 64; to > 0 && before === null; step *= 2) {
      const from = Math.max(0, to - step);
      before = (await order.units(container, from, to)).findLast(held)?.scalar ?? null;
      to = from;
    }
    let after: string | null = null;
    for (let from = last + 1, step = 64; from < total && after === null; step *= 2) {
      const to = Math.min(total, from + step);
      after = (await order.units(container, from, to)).find(held)?.scalar ?? null;
      from = to;
    }
    return { before, after };
  }

  /** The ranks `[start, end)` this window spans in the text `container` as it stands. */
  async ranks(order: Order, container: string): Promise<[number, number] | undefined> {
    const rank = async ([anchor, inclusive]: Bound, edge: number, after: boolean) => {
      if (anchor === null) return edge;
      const at = await order.rank(container, anchor);
      if (at === undefined)
        throw new Finding(`mark anchor ${idText(anchor)} is not in ${idText(container)}`);
      return inclusive === after ? at + 1 : at;
    };
    if (this.kind !== "span") return undefined;
    return [
      await rank(this.start, 0, false),
      await rank(this.end, await order.total(container), true),
    ];
  }

  /**
   * The mark keys a window carries over a scalar inserted after each of `scalars`, by insertion
   * index, where any: per key the highest mark held on the scalar's path whose window spans it and
   * ends past it, when it assigns.
   */
  static carried(
    scalars: readonly { readonly scalar: string; readonly marks: readonly string[] }[],
    marks: ReadonlyMap<string, Placed>,
  ): Record<string, string[]> {
    const carried: Record<string, string[]> = {};
    for (const [at, { scalar, marks: held }] of scalars.entries()) {
      const winners = new Map<string, Placed>();
      for (const id of held) {
        const mark = marks.get(id);
        if (mark === undefined) throw new Finding(`arena mark ${idText(id)} is not held`);
        const [end, through] = mark.window.end;
        if (mark.window.kind !== "span" || (through && end === scalar)) continue;
        const best = winners.get(mark.key);
        if (best === undefined || comparePriority(best.priority, mark.priority) < 0)
          winners.set(mark.key, mark);
      }
      const keys = [...winners]
        .flatMap(([key, { value }]) => (value === undefined ? [] : [key]))
        .toSorted(compareText);
      if (keys.length > 0) carried[String(at + 1)] = keys;
    }
    return carried;
  }

  /**
   * The marks that render on each of `scalars`, given the marks held on its path: per key the
   * highest, a retraction rendering nothing, in walk order and by key.
   */
  static render(
    scalars: readonly { readonly scalar: string; readonly marks: readonly string[] }[],
    marks: ReadonlyMap<string, Placed>,
  ): Rendered[] {
    return scalars.flatMap(({ scalar, marks: held }) => {
      const winners = new Map<string, Placed>();
      for (const id of held) {
        const mark = marks.get(id);
        if (mark === undefined) throw new Finding(`arena mark ${idText(id)} is not held`);
        const best = winners.get(mark.key);
        if (best === undefined || comparePriority(best.priority, mark.priority) < 0) {
          winners.set(mark.key, mark);
        }
      }
      return [...winners]
        .toSorted(([left], [right]) => compareText(left, right))
        .flatMap(([key, { value }]) => (value === undefined ? [] : [{ item: scalar, key, value }]));
    });
  }
}
