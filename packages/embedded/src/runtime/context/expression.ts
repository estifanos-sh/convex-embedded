import { refusal } from "./values";

/**
 * Convex's query builders as a handler calls them (`convex/server/impl` `filter_builder_impl.ts`,
 * `index_range_builder_impl.ts`, `search_filter_builder_impl.ts`, convex 1.51, Apache-2.0), with
 * their texts: each serializes to the shape Convex's syscalls take, carrying Convex values where
 * Convex carries their JSON. The value encoding holds no `undefined`: an `undefined` operand is
 * the node `{ $undefined: null }` beside `$literal`, and an `undefined` bound's or search
 * filter's `value` is left out.
 */

/** A filter expression: the serialized tree it stands for. */
export class Expression<T = unknown> {
  constructor(readonly tree: T) {}

  static serialize(this: void, operand: unknown): unknown {
    if (operand instanceof Expression) return operand.tree;
    return operand === undefined ? { $undefined: null } : { $literal: literal(operand) };
  }
}

/** The `q` a `.filter(q => ...)` predicate receives; `encode` serializes one operand. */
export class FilterBuilder<T = unknown> {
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

/** One bound of an index range: `{ type, fieldPath, value }`. */
export interface RangeBound {
  type: "Eq" | "Gt" | "Gte" | "Lt" | "Lte";
  fieldPath: string;
  value: unknown;
}

/** The `q` a `.withIndex(name, q => ...)` range receives; each builder is used once. */
export class RangeBuilder {
  private consumed = false;

  constructor(private readonly bounds: readonly RangeBound[] = []) {}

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

  export(): readonly RangeBound[] {
    this.consume();
    return this.bounds;
  }

  private bound(type: RangeBound["type"], fieldPath: string, value: unknown): RangeBuilder {
    this.consume();
    return new RangeBuilder([...this.bounds, { type, fieldPath, value: literal(value) }]);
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

/** One filter of a search: the text it searches, or a field it requires equal. */
export type SearchFilter =
  | { type: "Search"; fieldPath: unknown; value: unknown }
  | { type: "Eq"; fieldPath: unknown; value: unknown };

/** The `q` a `.withSearchIndex(name, q => ...)` filter receives; each builder is used once. */
export class SearchBuilder {
  private consumed = false;

  constructor(private readonly filters: readonly SearchFilter[] = []) {}

  search(fieldName: unknown, query: unknown): SearchBuilder {
    required(fieldName, 1, "search", "fieldName");
    required(query, 2, "search", "query");
    this.consume();
    return new SearchBuilder([
      ...this.filters,
      { type: "Search", fieldPath: fieldName, value: query },
    ]);
  }

  eq(...args: unknown[]): SearchBuilder {
    const [fieldName, value] = args;
    required(fieldName, 1, "eq", "fieldName");
    // Convex checks the value only when the call did not pass exactly two arguments.
    if (args.length !== 2) required(value, 2, "search", "value");
    this.consume();
    return new SearchBuilder([
      ...this.filters,
      { type: "Eq", fieldPath: fieldName, value: literal(value) },
    ]);
  }

  export(): readonly SearchFilter[] {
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

/**
 * An operand as Convex's builders take it, which `convexOrUndefinedToJson` converts as the call
 * is made: one that is no Convex value is refused then, in its words.
 */
function literal(operand: unknown): unknown {
  if (operand === undefined) return operand;
  const error = refusal(operand);
  if (error !== undefined) throw error;
  return operand;
}

/** Convex's `validateArg`: a missing argument is a `TypeError` naming it. */
export function required(arg: unknown, index: number, method: string, name: string): void {
  if (arg === undefined) {
    throw new TypeError(`Must provide arg ${index} \`${name}\` to \`${method}\``);
  }
}

/** Convex's `validateArgIsNonNegativeInteger`. */
export function natural(arg: unknown, index: number, method: string, name: string): void {
  if (typeof arg !== "number" || !Number.isInteger(arg) || arg < 0) {
    throw new TypeError(`Arg ${index} \`${name}\` to \`${method}\` must be a non-negative integer`);
  }
}
