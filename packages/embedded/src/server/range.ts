import type { GenericDocument, IndexRange, IndexRangeBuilder } from "convex/server";
import type { JSONValue } from "convex/values";

import { Value } from "../client/value";
import { Forwarded } from "../lib/forwarded";
import { record } from "../lib/record";
import type { Grown } from "../../../../docs/spec/queries/pagination.yaml";
import type { Convex } from "../../../../docs/spec/principles.yaml";

type Callback = (q: IndexRangeBuilder<GenericDocument, string[]>) => IndexRange;
type Bound = { type: (typeof TYPES)[number]; fieldPath: string; value: JSONValue };

const TYPES = ["Eq", "Gt", "Gte", "Lt", "Lte"] as const;

export class Range {
  constructor(readonly bounds: readonly Bound[] = []) {}

  /** {@link Convex} */
  static forwarded<T>(
    callback: Callback | undefined,
    into: (callback: Callback | undefined) => T,
  ): { range: Range; result: T } {
    if (callback === undefined) return { range: new Range(), result: into(undefined) };
    const { value, result } = new Forwarded<Range>(
      "An index range",
      "Index range callback must return its range builder.",
    ).call(callback, into, Range.decode);
    return { range: value, result };
  }

  /** {@link Convex} */
  static decode(this: void, built: unknown): Range | undefined {
    const expressions = record(built)?.rangeExpressions;
    if (!Array.isArray(expressions)) return undefined;
    const bounds: Bound[] = [];
    for (const expression of expressions) {
      const held = record(expression);
      const type = TYPES.find((each) => each === held?.type);
      const fieldPath = held?.fieldPath;
      if (held === undefined || type === undefined || typeof fieldPath !== "string")
        return undefined;
      bounds.push({ type, fieldPath, value: Value.decodeJson(held.value) });
    }
    return new Range(bounds);
  }

  get equal(): JSONValue[] {
    return this.bounds.flatMap(({ type, value }) => (type === "Eq" ? [value] : []));
  }

  /** {@link Grown} */
  get spelled(): JSONValue {
    return this.bounds.map(({ type, fieldPath, value }) => [type, fieldPath, value]);
  }
}
