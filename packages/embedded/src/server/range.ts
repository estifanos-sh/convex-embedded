import type { GenericDocument, IndexRange, IndexRangeBuilder } from "convex/server";
import { hostedError } from "../lib/error";

type Bound = { value: unknown; inclusive: boolean };

/**
 * An index range callback's calls, recorded: the equality prefix and the bounds on the field after
 * it. The callback runs on this as well as on Convex's builder, which reads the index.
 */
export class Range {
  private constructor(
    readonly equal: readonly unknown[],
    readonly lower: Bound | undefined,
    readonly upper: Bound | undefined,
  ) {}

  static record(
    callback: ((q: IndexRangeBuilder<GenericDocument, string[]>) => IndexRange) | undefined,
  ): Range {
    const empty = new Range([], undefined, undefined);
    if (callback === undefined) return empty;
    // The callback is typed by Convex's builder; `Range` answers the same calls.
    const recorded: unknown = callback(
      empty as unknown as IndexRangeBuilder<GenericDocument, string[]>,
    );
    if (!(recorded instanceof Range)) {
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "Index range callback must return its range builder.",
      );
    }
    return recorded;
  }

  eq(_field: string, value: unknown): Range {
    return new Range([...this.equal, value], this.lower, this.upper);
  }

  gt(_field: string, value: unknown): Range {
    return new Range(this.equal, { value, inclusive: false }, this.upper);
  }

  gte(_field: string, value: unknown): Range {
    return new Range(this.equal, { value, inclusive: true }, this.upper);
  }

  lt(_field: string, value: unknown): Range {
    return new Range(this.equal, this.lower, { value, inclusive: false });
  }

  lte(_field: string, value: unknown): Range {
    return new Range(this.equal, this.lower, { value, inclusive: true });
  }
}
