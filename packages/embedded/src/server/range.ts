import type { GenericDocument, IndexRange, IndexRangeBuilder } from "convex/server";

import { RangeBuilder } from "../runtime/context/expression";
import { hostedError } from "../lib/error";

type Bound = { value: unknown; inclusive: boolean };

/** An index range callback's calls, recorded: the equality prefix and the bounds after it. */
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
    // The callback is typed by Convex's builder; `RangeBuilder` answers the same calls.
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

  asked(index: string): Record<string, unknown> {
    const equal = this.equal.map((value) => (value === undefined ? { $undefined: null } : value));
    return { index, equal, lower: this.lower, upper: this.upper };
  }
}
