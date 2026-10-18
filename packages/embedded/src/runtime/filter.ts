import { convexToJson, type JSONValue, type Value } from "convex/values";

import { EmbeddedInvalidArgumentError, errorMessage } from "../lib/error";
import { Value as RuntimeValue } from "./value";

/** A filter term as `.filter` serializes it. */
class Term {
  constructor(readonly json: JSONValue) {}
}

/**
 * The receiver of a `filter` callback, answering Convex's filter-builder calls with the
 * expression convex-js serializes for them (`server/impl/filter_builder_impl.ts`), so the device
 * store and the deployment evaluate the one expression Convex defines.
 */
export class Filter {
  /** The expression `predicate` builds, a Convex `filter` callback typed by its builder `B`. */
  static serialize<B>(predicate: (q: B) => unknown): JSONValue {
    // The callback is typed by Convex's own filter builder; `Filter` answers the same calls.
    return Filter.term(predicate(new Filter() as unknown as B));
  }

  /** convex-js `serializeExpression`: a value that is no term is its literal. */
  private static term(value: unknown): JSONValue {
    if (value instanceof Term) return value.json;
    if (value === undefined) return { $literal: { $undefined: null } };
    RuntimeValue.settled(value, "a filter value");
    try {
      return { $literal: convexToJson(value as Value) };
    } catch (error) {
      throw new EmbeddedInvalidArgumentError(errorMessage(error));
    }
  }

  readonly eq = (l: unknown, r: unknown): Term => Filter.binary("$eq", l, r);
  readonly neq = (l: unknown, r: unknown): Term => Filter.binary("$neq", l, r);
  readonly lt = (l: unknown, r: unknown): Term => Filter.binary("$lt", l, r);
  readonly lte = (l: unknown, r: unknown): Term => Filter.binary("$lte", l, r);
  readonly gt = (l: unknown, r: unknown): Term => Filter.binary("$gt", l, r);
  readonly gte = (l: unknown, r: unknown): Term => Filter.binary("$gte", l, r);
  readonly add = (l: unknown, r: unknown): Term => Filter.binary("$add", l, r);
  readonly sub = (l: unknown, r: unknown): Term => Filter.binary("$sub", l, r);
  readonly mul = (l: unknown, r: unknown): Term => Filter.binary("$mul", l, r);
  readonly div = (l: unknown, r: unknown): Term => Filter.binary("$div", l, r);
  readonly mod = (l: unknown, r: unknown): Term => Filter.binary("$mod", l, r);
  readonly neg = (x: unknown): Term => new Term({ $neg: Filter.term(x) });
  readonly not = (x: unknown): Term => new Term({ $not: Filter.term(x) });
  readonly and = (...terms: unknown[]): Term =>
    new Term({ $and: terms.map((term) => Filter.term(term)) });
  readonly or = (...terms: unknown[]): Term =>
    new Term({ $or: terms.map((term) => Filter.term(term)) });
  readonly field = (fieldPath: string): Term => new Term({ $field: fieldPath });

  private static binary(op: string, l: unknown, r: unknown): Term {
    return new Term({ [op]: [Filter.term(l), Filter.term(r)] });
  }
}
