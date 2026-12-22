import type { JSONValue } from "convex/values";

import { Value } from "./value";
import { record } from "../lib/record";
import type { Filter as FilterLaw } from "../../../../docs/engineering/shape.yaml";

/** {@link FilterLaw} */
export class Filter {
  /** {@link FilterLaw} */
  static decode(this: void, built: unknown): JSONValue | undefined {
    if (typeof built === "boolean") return { $literal: built };
    if (built === undefined) return { $literal: { $undefined: null } };
    const expression = record(built);
    return expression !== undefined && Object.hasOwn(expression, "_isExpression")
      ? Value.decodeJson(expression.inner)
      : undefined;
  }
}
