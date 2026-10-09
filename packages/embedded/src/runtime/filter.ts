import { EmbeddedInvalidArgumentError } from "../lib/error";
import { fieldValue } from "../schema/field";
import { Value } from "./value";

type Row = Record<string, unknown>;

/** A filter term evaluated against each row; a value that is not one stands for itself. */
class Expression<T> {
  constructor(readonly at: (doc: Row) => T) {}

  static read(value: unknown, doc: Row): unknown {
    return value instanceof Expression ? value.at(doc) : value;
  }
}

type Comparison = "eq" | "neq" | "gt" | "gte" | "lt" | "lte";
type Arithmetic = "add" | "sub" | "mul" | "div" | "mod";

/**
 * The receiver of a `filter` callback, answering Convex's filter-builder calls with expressions:
 * the one evaluator of a Convex filter, on the device and on the deployment.
 */
export class Filter {
  /** The row test `predicate` builds, a Convex `filter` callback typed by its builder `B`. */
  static compile<B>(predicate: (q: B) => unknown): (doc: Row) => boolean {
    // The callback is typed by Convex's own filter builder; `Filter` answers the same calls.
    const expression = predicate(new Filter() as unknown as B);
    return (doc) => truth(Expression.read(expression, doc));
  }

  readonly eq = (l: unknown, r: unknown): Expression<boolean> => this.compare("eq", l, r);
  readonly neq = (l: unknown, r: unknown): Expression<boolean> => this.compare("neq", l, r);
  readonly lt = (l: unknown, r: unknown): Expression<boolean> => this.compare("lt", l, r);
  readonly lte = (l: unknown, r: unknown): Expression<boolean> => this.compare("lte", l, r);
  readonly gt = (l: unknown, r: unknown): Expression<boolean> => this.compare("gt", l, r);
  readonly gte = (l: unknown, r: unknown): Expression<boolean> => this.compare("gte", l, r);
  readonly add = (l: unknown, r: unknown): Expression<unknown> => this.arithmetic("add", l, r);
  readonly sub = (l: unknown, r: unknown): Expression<unknown> => this.arithmetic("sub", l, r);
  readonly mul = (l: unknown, r: unknown): Expression<unknown> => this.arithmetic("mul", l, r);
  readonly div = (l: unknown, r: unknown): Expression<unknown> => this.arithmetic("div", l, r);
  readonly mod = (l: unknown, r: unknown): Expression<unknown> => this.arithmetic("mod", l, r);

  neg(x: unknown): Expression<unknown> {
    return new Expression((doc) => {
      const value = Expression.read(x, doc);
      if (typeof value === "number" || typeof value === "bigint") return -value;
      throw new EmbeddedInvalidArgumentError("filter neg: value must be numeric");
    });
  }

  not(x: unknown): Expression<boolean> {
    return new Expression((doc) => !truth(Expression.read(x, doc)));
  }

  and(...terms: unknown[]): Expression<boolean> {
    return new Expression((doc) => terms.every((term) => truth(Expression.read(term, doc))));
  }

  or(...terms: unknown[]): Expression<boolean> {
    return new Expression((doc) => terms.some((term) => truth(Expression.read(term, doc))));
  }

  field(fieldPath: string): Expression<unknown> {
    return new Expression((doc) => fieldValue(doc, fieldPath));
  }

  private compare(op: Comparison, l: unknown, r: unknown): Expression<boolean> {
    return new Expression((doc) =>
      COMPARED[op](Value.compare(Expression.read(l, doc), Expression.read(r, doc))),
    );
  }

  private arithmetic(op: Arithmetic, l: unknown, r: unknown): Expression<unknown> {
    return new Expression((doc) => numeric(op, Expression.read(l, doc), Expression.read(r, doc)));
  }
}

const COMPARED: Record<Comparison, (c: number) => boolean> = {
  eq: (c) => c === 0,
  neq: (c) => c !== 0,
  lt: (c) => c < 0,
  lte: (c) => c <= 0,
  gt: (c) => c > 0,
  gte: (c) => c >= 0,
};

function numeric(op: Arithmetic, l: unknown, r: unknown): unknown {
  if (typeof l === "bigint" && typeof r === "bigint") return arithmetic(op, l, r);
  if (typeof l === "number" && typeof r === "number") return arithmetic(op, l, r);
  throw new EmbeddedInvalidArgumentError(`filter ${op}: values must have the same numeric type`);
}

function arithmetic<N extends number | bigint>(op: Arithmetic, l: N, r: N): N;
function arithmetic(op: Arithmetic, l: number, r: number): number {
  switch (op) {
    case "add":
      return l + r;
    case "sub":
      return l - r;
    case "mul":
      return l * r;
    case "div":
      return l / r;
    case "mod":
      return l % r;
  }
}

function truth(value: unknown): boolean {
  if (typeof value !== "boolean")
    throw new EmbeddedInvalidArgumentError("filter expression must evaluate to a boolean");
  return value;
}
