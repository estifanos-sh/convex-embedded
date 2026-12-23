import type { JSONValue } from "convex/values";

import { captured } from "./values";
import type { Built, Checked } from "../../../../../docs/spec/runtime/shim.yaml";
import type { Filter } from "../../../../../docs/spec/search/vector.yaml";

/** {@link Built} */

/** {@link Built} */
export class Expression<T extends JSONValue = JSONValue> {
  constructor(readonly tree: T) {}

  static serialize(this: void, operand: unknown): JSONValue {
    if (operand instanceof Expression) return operand.tree;
    return operand === undefined ? { $undefined: null } : { $literal: literal(operand) };
  }
}

/** {@link Built} */
export class FilterBuilder<T extends JSONValue = JSONValue> {
  constructor(private readonly encode: (operand: unknown) => T) {}

  eq = (left: unknown, right: unknown): Expression<{ [operator: string]: T | T[] }> =>
    this.binary("$eq", left, right);
  neq = (left: unknown, right: unknown): Expression<{ [operator: string]: T | T[] }> =>
    this.binary("$neq", left, right);
  lt = (left: unknown, right: unknown): Expression<{ [operator: string]: T | T[] }> =>
    this.binary("$lt", left, right);
  lte = (left: unknown, right: unknown): Expression<{ [operator: string]: T | T[] }> =>
    this.binary("$lte", left, right);
  gt = (left: unknown, right: unknown): Expression<{ [operator: string]: T | T[] }> =>
    this.binary("$gt", left, right);
  gte = (left: unknown, right: unknown): Expression<{ [operator: string]: T | T[] }> =>
    this.binary("$gte", left, right);
  add = (left: unknown, right: unknown): Expression<{ [operator: string]: T | T[] }> =>
    this.binary("$add", left, right);
  sub = (left: unknown, right: unknown): Expression<{ [operator: string]: T | T[] }> =>
    this.binary("$sub", left, right);
  mul = (left: unknown, right: unknown): Expression<{ [operator: string]: T | T[] }> =>
    this.binary("$mul", left, right);
  div = (left: unknown, right: unknown): Expression<{ [operator: string]: T | T[] }> =>
    this.binary("$div", left, right);
  mod = (left: unknown, right: unknown): Expression<{ [operator: string]: T | T[] }> =>
    this.binary("$mod", left, right);
  neg = (operand: unknown): Expression<{ [operator: string]: T | T[] }> =>
    new Expression({ $neg: this.encode(operand) });
  and = (...operands: unknown[]): Expression<{ [operator: string]: T | T[] }> =>
    new Expression({ $and: operands.map((operand) => this.encode(operand)) });
  or = (...operands: unknown[]): Expression<{ [operator: string]: T | T[] }> =>
    new Expression({ $or: operands.map((operand) => this.encode(operand)) });
  not = (operand: unknown): Expression<{ [operator: string]: T | T[] }> =>
    new Expression({ $not: this.encode(operand) });
  field = (fieldPath: string): Expression<{ $field: string }> =>
    new Expression({ $field: fieldPath });

  private binary(
    operator: string,
    left: unknown,
    right: unknown,
  ): Expression<{ [operator: string]: T | T[] }> {
    return new Expression({ [operator]: [this.encode(left), this.encode(right)] });
  }
}

/** {@link Filter} */
export class VectorFilterBuilder {
  eq = (fieldName: unknown, value: unknown): Expression => {
    if (typeof fieldName !== "string") {
      throw new Error("The first argument to `q.eq` must be a field name.");
    }
    return new Expression({
      $eq: [{ $field: fieldName }, { $literal: value === undefined ? [] : [literal(value)] }],
    });
  };

  or = (...operands: unknown[]): Expression =>
    new Expression({ $or: operands.map((operand) => VectorFilterBuilder.serialize(operand)) });

  static serialize(this: void, operand: unknown): JSONValue {
    if (operand instanceof Expression) return operand.tree;
    return { $literal: operand === undefined ? [] : [literal(operand)] };
  }
}

/** {@link Built} */
export type RangeBound = {
  type: "Eq" | "Gt" | "Gte" | "Lt" | "Lte";
  fieldPath: string;
  value?: JSONValue;
};

/** {@link Built} */
export class RangeBuilder {
  private consumed = false;

  constructor(private readonly bounds: RangeBound[] = []) {}

  eq(fieldName: string, value: unknown): RangeBuilder {
    return this.bound("Eq", fieldName, value);
  }

  gt(fieldName: string, value: unknown): RangeBuilder {
    return this.bound("Gt", fieldName, value);
  }

  gte(fieldName: string, value: unknown): RangeBuilder {
    return this.bound("Gte", fieldName, value);
  }

  lt(fieldName: string, value: unknown): RangeBuilder {
    return this.bound("Lt", fieldName, value);
  }

  lte(fieldName: string, value: unknown): RangeBuilder {
    return this.bound("Lte", fieldName, value);
  }

  export(): RangeBound[] {
    this.consume();
    return this.bounds;
  }

  private bound(type: RangeBound["type"], fieldPath: string, value: unknown): RangeBuilder {
    this.consume();
    return new RangeBuilder([
      ...this.bounds,
      { type, fieldPath, ...(value === undefined ? {} : { value: literal(value) }) },
    ]);
  }

  private consume(): void {
    if (this.consumed) {
      throw new Error(
        "IndexRangeBuilder has already been used! Chain your method calls like `q => q.eq(...).eq(...)`. See https://docs.convex.dev/using/indexes",
      );
    }
    this.consumed = true;
  }
}

/** {@link Built} */
export type SearchFilter =
  | { type: "Search"; fieldPath: JSONValue; value: JSONValue }
  | { type: "Eq"; fieldPath: JSONValue; value?: JSONValue };

/** {@link Built} */
export class SearchBuilder {
  private consumed = false;

  constructor(private readonly filters: SearchFilter[] = []) {}

  search(fieldName: unknown, query: unknown): SearchBuilder {
    required(fieldName, 1, "search", "fieldName");
    required(query, 2, "search", "query");
    this.consume();
    return new SearchBuilder([
      ...this.filters,
      { type: "Search", fieldPath: captured(fieldName), value: captured(query) },
    ]);
  }

  eq(...args: unknown[]): SearchBuilder {
    const [fieldName, value] = args;
    required(fieldName, 1, "eq", "fieldName");
    // docs/spec/runtime/shim.yaml, Built
    if (args.length !== 2) required(value, 2, "search", "value");
    this.consume();
    return new SearchBuilder([
      ...this.filters,
      {
        type: "Eq",
        fieldPath: captured(fieldName),
        ...(value === undefined ? {} : { value: literal(value) }),
      },
    ]);
  }

  export(): SearchFilter[] {
    this.consume();
    return this.filters;
  }

  private consume(): void {
    if (this.consumed) {
      throw new Error(
        "SearchFilterBuilder has already been used! Chain your method calls like `q => q.search(...).eq(...)`.",
      );
    }
    this.consumed = true;
  }
}

/** {@link Built} {@link Checked} */
function literal(operand: unknown): JSONValue {
  return captured(operand);
}

/** {@link Built} */
export function required(arg: unknown, index: number, method: string, name: string): void {
  if (arg === undefined) {
    throw new TypeError(`Must provide arg ${index} \`${name}\` to \`${method}\``);
  }
}

/** {@link Built} */
export function natural(arg: unknown, index: number, method: string, name: string): void {
  if (typeof arg !== "number" || !Number.isInteger(arg) || arg < 0) {
    throw new TypeError(`Arg ${index} \`${name}\` to \`${method}\` must be a non-negative integer`);
  }
}
