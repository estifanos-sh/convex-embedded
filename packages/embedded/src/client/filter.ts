import type { JSONValue } from "convex/values";

import { EmbeddedInvalidArgumentError, errorMessage } from "../lib/error";
import { record } from "../lib/record";
import { Value as RuntimeValue } from "./value";
import type { Filter as FilterLaw } from "../../../../docs/engineering/shape.yaml";

/** {@link FilterLaw} */
export class Filter {
  /** {@link FilterLaw} */
  static decode(this: void, built: unknown): JSONValue {
    const expression = record(built);
    if (expression !== undefined && Object.hasOwn(expression, "_isExpression"))
      return RuntimeValue.decodeJson(expression.inner);
    if (built === undefined) return { $literal: { $undefined: null } };
    RuntimeValue.settled(built, "a filter value");
    try {
      return { $literal: RuntimeValue.convexJson(built) };
    } catch (error) {
      throw new EmbeddedInvalidArgumentError(errorMessage(error));
    }
  }
}
