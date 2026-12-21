import type { GenericDocument, IndexRange, IndexRangeBuilder } from "convex/server";

import { fieldValue } from "../schema/field";
import { IndexKey } from "./key";
import type { Position } from "./position";
import type { Range } from "./range";
import type { Staged } from "../../../../docs/spec/queries/pagination.yaml";

type RangeBuilder = IndexRangeBuilder<GenericDocument, string[]>;
export type RangeCallback = (q: RangeBuilder) => IndexRange;
interface Bounds extends IndexRange {
  eq(field: string, value: unknown): Bounds;
  gt(field: string, value: unknown): Bounds;
  gte(field: string, value: unknown): Bounds;
  lt(field: string, value: unknown): Bounds;
  lte(field: string, value: unknown): Bounds;
}

type Reach = "stages" | "whole" | "none";

/** {@link Staged} */
export class Seek {
  readonly near: Uint8Array;

  private constructor(
    readonly at: Position,
    private readonly names: readonly string[],
    private readonly equal: readonly unknown[],
    private readonly fields: readonly string[],
    private readonly bounds: Range,
    private readonly order: "asc" | "desc",
    private readonly reach: Reach,
    private readonly end: Position | undefined,
  ) {
    this.near = at.near(order);
  }

  /** {@link Staged} */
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
      if (at < shared) continue;
      yield (q) => this.#bounded(q, fixed, at, from, { value: pin[at], inclusive: false });
      yield* this.#ending(pin, at + 1);
      return;
    }
    if (pin !== undefined) yield* this.#ending(pin, depth);
  }

  *#ending(pin: readonly unknown[], from: number): Generator<RangeCallback> {
    for (let at = from; at < pin.length; at += 1) {
      const fixed = pin.slice(0, at);
      yield (q) => this.#bounded(q, fixed, at, undefined, { value: pin[at], inclusive: false });
    }
    yield (q) => this.#bounded(q, pin, pin.length, undefined, undefined);
  }

  /** {@link Staged} */
  #pin(): readonly unknown[] | undefined {
    const end = this.end?.key;
    if (end === undefined) return undefined;
    const pin = end.slice(0, this.fields.filter((field) => field !== "_id").length);
    return pin.some((value) => value === undefined) ? undefined : pin;
  }

  static #shared(key: readonly unknown[], pin: readonly unknown[], depth: number): number {
    let shared = 0;
    while (
      shared < Math.min(depth, pin.length) &&
      IndexKey.compare(IndexKey.encode([key[shared]]), IndexKey.encode([pin[shared]])) === 0
    )
      shared += 1;
    return shared;
  }

  static #depth(at: Position, fields: readonly string[]): number {
    return Math.min(at.key.length, fields.filter((field) => field !== "_id").length);
  }

  #near(): Range["lower"] {
    return this.order === "asc" ? this.bounds.lower : this.bounds.upper;
  }

  #far(): Range["upper"] {
    return this.order === "asc" ? this.bounds.upper : this.bounds.lower;
  }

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
    let built = q as unknown as Bounds;
    for (const [index, name] of this.names.entries()) built = built.eq(name, this.equal[index]);
    return built;
  }

  key(row: GenericDocument): Uint8Array {
    return IndexKey.encode(this.fields.map((field) => fieldValue(row, field)));
  }

  past(at: Uint8Array): boolean {
    const order = IndexKey.compare(at, this.near);
    if (this.order === "asc") return order > 0;
    return order <= 0;
  }
}
