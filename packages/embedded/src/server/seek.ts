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
  }): Seek {
    const { at, names, equal, fields, range, order } = options;
    const seek = (reach: Reach) => new Seek(at, names, equal, fields, range, order, reach);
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
   * The index ranges past the key, in the read's order. The deepest holds rows at the key itself
   * too, which `past` tells apart.
   */
  *stages(): Generator<RangeCallback> {
    if (this.reach === "whole") yield (q) => this.#whole(q);
    if (this.reach !== "stages") return;
    const depth = Seek.#depth(this.at, this.fields);
    const deepest = Array.from({ length: depth }, (_, at) => at).toReversed();
    for (const [index, at] of deepest.entries()) yield (q) => this.#stage(q, at, index === 0);
  }

  /**
   * How many of the key's values the stages fix: its values on the fields a range can bound. The
   * id closes every key and no range bounds it, so the deepest stage bounds the field before.
   */
  static #depth(at: Position, fields: readonly string[]): number {
    return Math.min(at.key.length, fields.filter((field) => field !== "_id").length);
  }

  /** The stage that fixes the key's first `at` values and bounds the next past the key's. */
  #stage(q: RangeBuilder, at: number, inclusive: boolean): IndexRange {
    const { key } = this.at;
    let built = this.#prefix(q);
    for (const [index, field] of this.fields.slice(0, at).entries())
      built = built.eq(field, key[index]);
    const field = this.fields[at] ?? "";
    const value = key[at];
    const far = this.order === "asc" ? this.bounds.upper : this.bounds.lower;
    if (this.order === "asc") {
      built = inclusive ? built.gte(field, value) : built.gt(field, value);
      if (at === 0 && far !== undefined)
        built = far.inclusive ? built.lte(field, far.value) : built.lt(field, far.value);
      return built;
    }
    if (at === 0 && far !== undefined)
      built = far.inclusive ? built.gte(field, far.value) : built.gt(field, far.value);
    return inclusive ? built.lte(field, value) : built.lt(field, value);
  }

  /** The read's own range: its equality prefix and its bounds on the first field past it. */
  #whole(q: RangeBuilder): IndexRange {
    let built = this.#prefix(q);
    // A read bounds only the first field past its prefix; one that pins every field has no bound.
    const field = this.fields[0] ?? "_id";
    const { lower, upper } = this.bounds;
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
