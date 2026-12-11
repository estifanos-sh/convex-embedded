import { convexToJson, type JSONValue, type Value } from "convex/values";

import { Expression, FilterBuilder } from "../runtime/context/expression";
import { EmbeddedInvalidArgumentError, errorMessage } from "../lib/error";
import { Value as RuntimeValue } from "./value";
import type { Filter as FilterLaw } from "../../../../docs/engineering/shape.yaml";

/** {@link FilterLaw} */
export class Filter {
  /** {@link FilterLaw} */
  static encode<B>(predicate: (q: B) => unknown): JSONValue {
    // docs/engineering/shape.yaml, Filter
    return Filter.term(predicate(new FilterBuilder(Filter.term) as unknown as B));
  }

  /** {@link FilterLaw} */
  private static term(this: void, value: unknown): JSONValue {
    if (value instanceof Expression) return value.tree;
    if (value === undefined) return { $literal: { $undefined: null } };
    RuntimeValue.settled(value, "a filter value");
    try {
      return { $literal: convexToJson(value as Value) };
    } catch (error) {
      throw new EmbeddedInvalidArgumentError(errorMessage(error));
    }
  }
}
