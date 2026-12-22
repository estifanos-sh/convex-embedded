import type { GenericDocument, IndexRange, IndexRangeBuilder } from "convex/server";
import type { JSONValue } from "convex/values";

import { Value } from "../client/value";

import { RangeBuilder } from "../runtime/context/expression";
import { hostedError } from "../lib/error";
import type { Grown } from "../../../../docs/spec/queries/pagination.yaml";

type Bound = { value: unknown; inclusive: boolean };

export class Range {
  constructor(
    readonly equal: readonly unknown[] = [],
    readonly lower?: Bound,
    readonly upper?: Bound,
  ) {}

  static record(
    callback: ((q: IndexRangeBuilder<GenericDocument, string[]>) => IndexRange) | undefined,
  ): Range {
    if (callback === undefined) return new Range();
    const recorded: unknown = callback(
      new RangeBuilder() as unknown as IndexRangeBuilder<GenericDocument, string[]>,
    );
    if (!(recorded instanceof RangeBuilder)) {
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "Index range callback must return its range builder.",
      );
    }
    const equal: unknown[] = [];
    let lower: Bound | undefined;
    let upper: Bound | undefined;
    for (const { type, value } of recorded.export()) {
      if (type === "Eq") equal.push(value);
      else if (type === "Gt" || type === "Gte") lower = { value, inclusive: type === "Gte" };
      else upper = { value, inclusive: type === "Lte" };
    }
    return new Range(equal, lower, upper);
  }

  /** {@link Grown} */
  get spelled(): JSONValue {
    const spell = (value: unknown): JSONValue => Value.convexJson(Value.check(value));
    const bound = (at: Bound | undefined): JSONValue =>
      at === undefined ? null : [spell(at.value), at.inclusive];
    return [this.equal.map(spell), bound(this.lower), bound(this.upper)];
  }
}
