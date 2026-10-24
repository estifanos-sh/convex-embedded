import type { GenericDocument, IndexRange, IndexRangeBuilder } from "convex/server";

import { fieldValue } from "../schema/field";
import { IndexKey } from "./key";
import type { Position } from "./position";
import type { Range } from "./range";

type RangeBuilder = IndexRangeBuilder<GenericDocument, string[]>;
export type RangeCallback = (q: RangeBuilder) => IndexRange;
/** An index range builder over any index's fields, as the read's own range names them. */
interface Bounds extends IndexRange {
  eq(field: string, value: unknown): Bounds;
  gt(field: string, value: unknown): Bounds;
  gte(field: string, value: unknown): Bounds;
  lt(field: string, value: unknown): Bounds;
  lte(field: string, value: unknown): Bounds;
}

/**
 * How a seek reads: the stages past its key, the read's whole range when the key stands before
 * it, or nothing when the key stands past it.
 */
type Reach = "stages" | "whole" | "none";

/**
 * The rows of an index read past a key `(f1..fn, _creationTime, _id)` — a device's boundary, or
 * the last row of the page before — as the union of the index ranges that hold them, read in
 * order. Each stage pins a prefix of the key by equality and bounds the next field past the key's
 * value on it, deepest first, so the last stage is the read's own range past the key's first
 * value. A seek reads each stage as its own Convex index range, lazily, and never the rows tied
 * with the key before it; the first stage alone holds rows at the key itself, which `past` drops.
 * A pinned seek ends its stages at the pin the same way, mirrored: the stage whose prefix the pin
 * shares reads short of the pin's value there, and the pin's own prefixes follow, deepest last, so
 * its stream ends at the pin, as Convex's read of a page with its `endCursor` does, rather than at
 * the row past it: a write past the pin runs the page's watch no more than Convex's would.
 * So a seek touches the rows it returns and at most `n + 1` range starts, and `n` is fixed by the
 * schema.
 */
export class Seek {
  /** The key a page past the position starts after, in the read's order. */
  readonly near: Uint8Array;

  private constructor(
    /** Where the seek stands: a page holds the rows past it. */
    readonly at: Position,
    /** The read's equality prefix: its fields and their values. */
    private readonly names: readonly string[],
    private readonly equal: readonly unknown[],
    /** The index fields past the prefix, `_creationTime` and `_id` last. */
    private readonly fields: readonly string[],
    private readonly bounds: Range,
    private readonly order: "asc" | "desc",
    private readonly reach: Reach,
    /** Where a pinned page ends. */
    private readonly end: Position | undefined,
  ) {
    this.near = at.near(order);
  }

  /**
   * The seek past `at`. One whose key names no value on the read's first field, or lies before
   * the read's range, reads that range whole: every row of it is past the key. One whose key lies
   * past the range reads nothing.
   */
  static open(options: {
    at: Position;
    names: readonly string[];
    equal: readonly unknown[];
    fields: readonly string[];
    range: Range;
    order: "asc" | "desc";
    end?: Position;
  }): Seek {
    const { at, names, equal, fields, range, order } = options;
    const seek = (reach: Reach) =>
      new Seek(at, names, equal, fields, range, order, reach, options.end);
    const [value] = at.key;
    if (Seek.#depth(at, fields) === 0) return seek("whole");
    const asc = order === "asc";
    // Where the key's first value stands against a bound, in the read's order.
    const toward = (bound: { value: unknown }) => {
      const order = Math.sign(
        IndexKey.compare(IndexKey.encode([value]), IndexKey.encode([bound.value])),
      );
      return asc ? order : -order;
    };
    const start = asc ? range.lower : range.upper;
    if (start !== undefined) {
      const before = toward(start);
      if (before < 0 || (before === 0 && !start.inclusive)) return seek("whole");
    }
    const end = asc ? range.upper : range.lower;
    if (end !== undefined) {
      const past = toward(end);
      if (past > 0 || (past === 0 && !end.inclusive)) return seek("none");
    }
    return seek("stages");
  }

  /**
   * The index ranges past the key, in the read's order, and for a pinned seek up to the pin. The
   * deepest holds rows at the key itself too, which `past` tells apart.
   */
  *stages(): Generator<RangeCallback> {
    if (this.reach === "none") return;
    const pin = this.#pin();
    if (this.reach === "whole") {
      if (pin === undefined) {
        yield (q) => this.#bounded(q, [], 0, this.#near(), this.#far());
        return;
      }
      yield (q) => this.#bounded(q, [], 0, this.#near(), { value: pin[0], inclusive: false });
      yield* this.#ending(pin, 1);
      return;
    }
    const { key } = this.at;
    const depth = Seek.#depth(this.at, this.fields);
    const shared = pin === undefined ? undefined : Seek.#shared(key, pin, depth);
    for (let at = depth - 1; at >= 0; at -= 1) {
      const from = { value: key[at], inclusive: at === depth - 1 };
      const fixed = key.slice(0, at);
      if (pin === undefined || shared === undefined || at > shared) {
        yield (q) => this.#bounded(q, fixed, at, from, at === 0 ? this.#far() : undefined);
        continue;
      }
      // A stage of a prefix the pin shares past it reads past the pin: it holds no row of the page.
      if (at < shared) continue;
      yield (q) => this.#bounded(q, fixed, at, from, { value: pin[at], inclusive: false });
      yield* this.#ending(pin, at + 1);
      return;
    }
    if (pin !== undefined) yield* this.#ending(pin, depth);
  }

  /**
   * The ranges from the pin's prefix of `from` values to the pin: for each deeper field, the rows
   * holding the pin's values before it and short of the pin's value on it, then the rows holding
   * the pin's every value but its id, which the page reads through the pin.
   */
  *#ending(pin: readonly unknown[], from: number): Generator<RangeCallback> {
    for (let at = from; at < pin.length; at += 1) {
      const fixed = pin.slice(0, at);
      yield (q) => this.#bounded(q, fixed, at, undefined, { value: pin[at], inclusive: false });
    }
    yield (q) => this.#bounded(q, pin, pin.length, undefined, undefined);
  }

  /**
   * The pin's values on the fields a range can bound, so the stages end where a page with its
   * `endCursor` does and its watch runs again on no write past it, or none for a seek with no pin,
   * or one with no value on such a field, which its stream reads through instead.
   */
  #pin(): readonly unknown[] | undefined {
    const end = this.end?.key;
    if (end === undefined) return undefined;
    const pin = end.slice(0, this.fields.filter((field) => field !== "_id").length);
    return pin.some((value) => value === undefined) ? undefined : pin;
  }

  /** How many leading values of `key`, up to `depth`, the pin holds too. */
  static #shared(key: readonly unknown[], pin: readonly unknown[], depth: number): number {
    let shared = 0;
    while (
      shared < Math.min(depth, pin.length) &&
      IndexKey.compare(IndexKey.encode([key[shared]]), IndexKey.encode([pin[shared]])) === 0
    )
      shared += 1;
    return shared;
  }

  /**
   * How many of the key's values the stages fix: its values on the fields a range can bound. The
   * id closes every key and no range bounds it, so the deepest stage bounds the field before.
   */
  static #depth(at: Position, fields: readonly string[]): number {
    return Math.min(at.key.length, fields.filter((field) => field !== "_id").length);
  }

  /** The range's own bound where the read starts, in its order. */
  #near(): Range["lower"] {
    return this.order === "asc" ? this.bounds.lower : this.bounds.upper;
  }

  /** The range's own bound where the read ends, in its order. */
  #far(): Range["upper"] {
    return this.order === "asc" ? this.bounds.upper : this.bounds.lower;
  }

  /**
   * The range that fixes the first `fixed` fields to their values and bounds field `at` from
   * `from` to `to` in the read's order. A read that fixes every field it may bound has no bound.
   */
  #bounded(
    q: RangeBuilder,
    fixed: readonly unknown[],
    at: number,
    from: Range["lower"],
    to: Range["upper"],
  ): IndexRange {
    let built = this.#prefix(q);
    for (const [index, value] of fixed.entries()) built = built.eq(this.fields[index] ?? "", value);
    const field = this.fields[at] ?? "_id";
    const [lower, upper] = this.order === "asc" ? [from, to] : [to, from];
    if (lower !== undefined)
      built = lower.inclusive ? built.gte(field, lower.value) : built.gt(field, lower.value);
    if (upper !== undefined)
      built = upper.inclusive ? built.lte(field, upper.value) : built.lt(field, upper.value);
    return built;
  }

  #prefix(q: RangeBuilder): Bounds {
    // Convex types a builder by the index it was declared with; this one builds over any index.
    let built = q as unknown as Bounds;
    for (const [index, name] of this.names.entries()) built = built.eq(name, this.equal[index]);
    return built;
  }

  /** Whether `row` sorts after the seek's position in the read's order. */
  past(row: GenericDocument): boolean {
    const order = IndexKey.compare(
      IndexKey.encode(this.fields.map((field) => fieldValue(row, field))),
      this.near,
    );
    if (this.order === "asc") return order > 0;
    return order <= 0;
  }
}
