import type { GenericDocument, IndexRange, IndexRangeBuilder } from "convex/server";
import type { JSONValue } from "convex/values";

import { Value } from "../client/value";

import { RangeBuilder, type RangeBound } from "../runtime/context/expression";
import { Forwarded } from "../lib/forwarded";
import type { Grown } from "../../../../docs/spec/queries/pagination.yaml";
import type { Convex } from "../../../../docs/spec/principles.yaml";

type Bound = { value: unknown; inclusive: boolean };
type Callback = (q: IndexRangeBuilder<GenericDocument, string[]>) => IndexRange;
type Chain = {
  [K in "eq" | "gt" | "gte" | "lt" | "lte"]: (field: string, value: unknown) => Chain;
};

/** {@link Convex} */
class Forward {
  constructor(
    readonly inner: Chain,
    readonly recorded: RangeBuilder,
  ) {}

  eq(field: string, value: unknown): Forward {
    return this.#step("eq", field, value);
  }

  gt(field: string, value: unknown): Forward {
    return this.#step("gt", field, value);
  }

  gte(field: string, value: unknown): Forward {
    return this.#step("gte", field, value);
  }

  lt(field: string, value: unknown): Forward {
    return this.#step("lt", field, value);
  }

  lte(field: string, value: unknown): Forward {
    return this.#step("lte", field, value);
  }

  #step(method: keyof Chain, field: string, value: unknown): Forward {
    return new Forward(this.inner[method](field, value), this.recorded[method](field, value));
  }
}

export class Range {
  constructor(readonly bounds: readonly RangeBound[] = []) {}

  /** {@link Convex} */
  static forwarded<T>(
    callback: Callback | undefined,
    into: (callback: Callback | undefined) => T,
  ): { range: Range; result: T } {
    if (callback === undefined) return { range: new Range(), result: into(undefined) };
    const { value, result } = new Forwarded<readonly RangeBound[]>(
      "An index range",
      "Index range callback must return its range builder.",
    ).call(
      callback,
      into,
      (q) => new Forward(q as unknown as Chain, new RangeBuilder()),
      (recorded) =>
        recorded instanceof Forward ? [recorded.inner, recorded.recorded.export()] : undefined,
    );
    return { range: new Range(value), result };
  }

  get equal(): unknown[] {
    return this.bounds.flatMap(({ type, value }) => (type === "Eq" ? [value] : []));
  }

  get lower(): Bound | undefined {
    const bound = this.bounds.find(({ type }) => type === "Gt" || type === "Gte");
    return bound === undefined
      ? undefined
      : { value: bound.value, inclusive: bound.type === "Gte" };
  }

  get upper(): Bound | undefined {
    const bound = this.bounds.find(({ type }) => type === "Lt" || type === "Lte");
    return bound === undefined
      ? undefined
      : { value: bound.value, inclusive: bound.type === "Lte" };
  }

  /** {@link Grown} */
  static spell(this: void, value: unknown): JSONValue {
    return value === undefined ? { $undefined: null } : Value.convexJson(Value.check(value));
  }

  /** {@link Grown} */
  get spelled(): JSONValue {
    const bound = (at: Bound | undefined): JSONValue =>
      at === undefined ? null : [Range.spell(at.value), at.inclusive];
    return [this.equal.map(Range.spell), bound(this.lower), bound(this.upper)];
  }
}
