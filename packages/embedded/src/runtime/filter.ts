import { convexToJson, type JSONValue, type Value } from "convex/values";

import { Expression, FilterBuilder } from "../device/context/expression";
import { EmbeddedInvalidArgumentError, errorMessage } from "../lib/error";
import { Value as RuntimeValue } from "./value";

/**
 * The expression a `filter` callback builds, as convex-js serializes it
 * (`server/impl/filter_builder_impl.ts`), so the device store and the deployment evaluate the one
 * expression Convex defines.
 */
export class Filter {
  /** The expression `predicate` builds, a Convex `filter` callback typed by its builder `B`. */
  static serialize<B>(predicate: (q: B) => unknown): JSONValue {
    // The callback is typed by Convex's own filter builder; `FilterBuilder` answers the same calls.
    return Filter.term(predicate(new FilterBuilder(Filter.term) as unknown as B));
  }

  /** convex-js `serializeExpression`: a value that is no term is its literal. */
  private static term(this: void, value: unknown): JSONValue {
    if (value instanceof Expression) return value.tree as JSONValue;
    if (value === undefined) return { $literal: { $undefined: null } };
    RuntimeValue.settled(value, "a filter value");
    try {
      return { $literal: convexToJson(value as Value) };
    } catch (error) {
      throw new EmbeddedInvalidArgumentError(errorMessage(error));
    }
  }
}
