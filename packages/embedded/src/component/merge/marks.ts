import type { MergeScalar, Priority } from "../../merge/model";
import { comparePriority, compareText } from "../../merge/priority";
import type { Order, Unit } from "./order";
import { Finding } from "./tree";

/** One end of a window: an anchor scalar it holds or stops beside, or the text's edge (`null`). */
type Bound = readonly [anchor: string | null, inclusive: boolean];

/** The scalars a mark names, how its ends stick, and how it renders, as a values entry holds it. */
export interface Placed {
  readonly id: string;
  readonly priority: Priority;
  readonly key: string;
  /** What the mark assigns; `undefined` for a retraction, which renders nothing and wins alike. */
  readonly value: MergeScalar | undefined;
  readonly scalars: readonly string[];
  readonly window: Window;
}

/** A mark rendered on one scalar: the key it holds and the value it assigns there. */
export interface Rendered {
  readonly item: string;
  readonly key: string;
  readonly value: MergeScalar;
}

/** `op/offset` as the insertion that wrote it. */
const insertionOf = (scalar: string) => scalar.slice(0, scalar.lastIndexOf("/"));

/**
 * A mark's window as its author held the text, frozen when the mark is folded, as `State` reads
 * its run: a mark whose named run skips a scalar its author held covers nothing; one naming no
 * scalar its author held covers only what it names; any other covers what it names and, between
 * its ends, every scalar whose insertion its author had not seen. A fixed end holds the named
 * scalar furthest out, and an expanding one stops beside the scalar its author held next to it, or
 * at the text's edge, so a later insertion there falls inside. Scalars never reorder, so the
 * window holds as the text changes; `known` keeps the insertions inside it the author had seen.
 */
export class Window {
  private constructor(
    readonly kind: "skip" | "named" | "span",
    readonly start: Bound = [null, false],
    readonly end: Bound = [null, false],
    readonly known: ReadonlySet<string> = new Set(),
  ) {}

  static readonly skip = new Window("skip");
  static readonly named = new Window("named");

  encode(): string {
    if (this.kind !== "span") return JSON.stringify([this.kind]);
    const [from, fromHeld] = this.start;
    const [to, toHeld] = this.end;
    return JSON.stringify([
      this.kind,
      from,
      fromHeld ? 1 : 0,
      to,
      toHeld ? 1 : 0,
      ...[...this.known].toSorted(),
    ]);
  }

  static decode(this: void, text: string): Window {
    const parsed: unknown = JSON.parse(text);
    const [kind, from, fromHeld, to, toHeld, ...known]: unknown[] = Array.isArray(parsed)
      ? parsed
      : [];
    if (kind === "skip" && from === undefined) return Window.skip;
    if (kind === "named" && from === undefined) return Window.named;
    const anchor = (value: unknown) => value === null || typeof value === "string";
    if (
      kind !== "span" ||
      !anchor(from) ||
      !anchor(to) ||
      (fromHeld !== 0 && fromHeld !== 1) ||
      (toHeld !== 0 && toHeld !== 1) ||
      !known.every((each) => typeof each === "string")
    ) {
      throw new Finding("arena mark window is malformed");
    }
    return new Window(
      "span",
      [from as string | null, fromHeld === 1],
      [to as string | null, toHeld === 1],
      new Set(known as string[]),
    );
  }

  /**
   * The window of a mark naming `scalars` of the text `container` with these `ends`, as its
   * author held the text: `knows` is whether the author had seen an operation, its own group's
   * earlier ones included.
   */
  static async freeze(
    order: Order,
    container: string,
    scalars: readonly string[],
    ends: { readonly start: string; readonly end: string },
    knows: (operation: string) => boolean,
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
    const held = (unit: Unit) =>
      knows(unit.op) && !(unit.retractions ?? []).some((retraction) => knows(retraction));
    const inside = await order.units(container, first.rank, last.rank + 1);
    if (inside.some((unit) => held(unit) && !named.has(unit.scalar))) return Window.skip;
    const seen = inside.map((unit, at) => ({ rank: first.rank + at, unit }));
    const total = await order.total(container);
    let before: { rank: number; unit: Unit } | undefined;
    for (let to = first.rank, step = 64; to > 0 && before === undefined; step *= 2) {
      const from = Math.max(0, to - step);
      const units = await order.units(container, from, to);
      for (let at = units.length - 1; at >= 0; at -= 1) {
        const unit = units[at];
        if (unit === undefined) continue;
        if (held(unit)) {
          before = { rank: from + at, unit };
          break;
        }
        seen.push({ rank: from + at, unit });
      }
      to = from;
    }
    let after: { rank: number; unit: Unit } | undefined;
    for (let from = last.rank + 1, step = 64; from < total && after === undefined; step *= 2) {
      const to = Math.min(total, from + step);
      const units = await order.units(container, from, to);
      for (const [at, unit] of units.entries()) {
        if (held(unit)) {
          after = { rank: from + at, unit };
          break;
        }
        seen.push({ rank: from + at, unit });
      }
      from = to;
    }
    const fixedStart = ends.start === "fixed";
    const fixedEnd = ends.end === "fixed";
    const start = fixedStart ? first.rank : before === undefined ? 0 : before.rank + 1;
    const end = fixedEnd ? last.rank + 1 : after === undefined ? total : after.rank;
    const known = new Set(
      seen
        .filter(({ rank, unit }) => rank >= start && rank < end && knows(unit.op))
        .map(({ unit }) => unit.op),
    );
    return new Window(
      "span",
      fixedStart ? [first.scalar, true] : [before?.unit.scalar ?? null, false],
      fixedEnd ? [last.scalar, true] : [after?.unit.scalar ?? null, false],
      known,
    );
  }

  /** The ranks `[start, end)` this window spans in the text `container` as it stands. */
  async ranks(order: Order, container: string): Promise<[number, number] | undefined> {
    const rank = async ([anchor, inclusive]: Bound, edge: number, after: boolean) => {
      if (anchor === null) return edge;
      const at = await order.rank(container, anchor);
      if (at === undefined) throw new Finding(`mark anchor ${anchor} is not in ${container}`);
      return inclusive === after ? at + 1 : at;
    };
    if (this.kind !== "span") return undefined;
    return [
      await rank(this.start, 0, false),
      await rank(this.end, await order.total(container), true),
    ];
  }

  /**
   * Per rendered scalar of the text `container`, the marks that render there, each key's highest
   * mark winning and a retraction rendering nothing, in walk order and by key.
   */
  static async render(
    order: Order,
    container: string,
    marks: readonly Placed[],
    rendered: readonly string[],
  ): Promise<Rendered[]> {
    const winners = new Map<string, Map<string, Placed>>();
    const offer = (scalar: string, mark: Placed) => {
      const keys = winners.get(scalar) ?? new Map<string, Placed>();
      const held = keys.get(mark.key);
      if (held === undefined || comparePriority(held.priority, mark.priority) < 0) {
        keys.set(mark.key, mark);
      }
      winners.set(scalar, keys);
    };
    for (const mark of marks) {
      const { window } = mark;
      if (window.kind === "skip") continue;
      const named = new Set(mark.scalars);
      for (const scalar of named) offer(scalar, mark);
      const span = await window.ranks(order, container);
      if (span === undefined) continue;
      for (const unit of await order.units(container, span[0], span[1])) {
        if (unit.retractions !== undefined || named.has(unit.scalar)) continue;
        if (!window.known.has(unit.op)) offer(unit.scalar, mark);
      }
    }
    return rendered.flatMap((item) =>
      [...(winners.get(item) ?? new Map<string, Placed>())]
        .toSorted(([left], [right]) => compareText(left, right))
        .flatMap(([key, { value }]) => (value === undefined ? [] : [{ item, key, value }])),
    );
  }
}
