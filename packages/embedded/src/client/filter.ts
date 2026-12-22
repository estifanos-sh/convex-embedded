import type { JSONValue } from "convex/values";

import { Expression, FilterBuilder } from "../runtime/context/expression";
import { EmbeddedInvalidArgumentError, errorMessage } from "../lib/error";
import { Value as RuntimeValue } from "./value";
import { Forwarded } from "../lib/forwarded";
import type { Filter as FilterLaw } from "../../../../docs/engineering/shape.yaml";
import type { Convex } from "../../../../docs/spec/principles.yaml";

type Binary = "eq" | "neq" | "lt" | "lte" | "gt" | "gte" | "add" | "sub" | "mul" | "div" | "mod";
type Built = { [K in Binary]: (left: unknown, right: unknown) => unknown } & {
  [K in "neg" | "not"]: (operand: unknown) => unknown;
} & { [K in "and" | "or"]: (...operands: unknown[]) => unknown } & {
  field: (fieldPath: string) => unknown;
};

/** {@link Convex} */
class Both {
  constructor(
    readonly inner: unknown,
    readonly ours: unknown,
  ) {}

  static inner(this: void, operand: unknown): unknown {
    return operand instanceof Both ? operand.inner : operand;
  }

  static ours(this: void, operand: unknown): unknown {
    return operand instanceof Both ? operand.ours : operand;
  }
}

/** {@link Convex} */
class Forward implements Built {
  constructor(
    private readonly inner: Built,
    private readonly ours: FilterBuilder<JSONValue>,
  ) {}

  eq = (left: unknown, right: unknown): Both => this.#binary("eq", left, right);
  neq = (left: unknown, right: unknown): Both => this.#binary("neq", left, right);
  lt = (left: unknown, right: unknown): Both => this.#binary("lt", left, right);
  lte = (left: unknown, right: unknown): Both => this.#binary("lte", left, right);
  gt = (left: unknown, right: unknown): Both => this.#binary("gt", left, right);
  gte = (left: unknown, right: unknown): Both => this.#binary("gte", left, right);
  add = (left: unknown, right: unknown): Both => this.#binary("add", left, right);
  sub = (left: unknown, right: unknown): Both => this.#binary("sub", left, right);
  mul = (left: unknown, right: unknown): Both => this.#binary("mul", left, right);
  div = (left: unknown, right: unknown): Both => this.#binary("div", left, right);
  mod = (left: unknown, right: unknown): Both => this.#binary("mod", left, right);
  neg = (operand: unknown): Both =>
    new Both(this.inner.neg(Both.inner(operand)), this.ours.neg(Both.ours(operand)));
  not = (operand: unknown): Both =>
    new Both(this.inner.not(Both.inner(operand)), this.ours.not(Both.ours(operand)));
  and = (...operands: unknown[]): Both =>
    new Both(
      this.inner.and(...operands.map(Both.inner)),
      this.ours.and(...operands.map(Both.ours)),
    );
  or = (...operands: unknown[]): Both =>
    new Both(this.inner.or(...operands.map(Both.inner)), this.ours.or(...operands.map(Both.ours)));
  field = (fieldPath: string): Both =>
    new Both(this.inner.field(fieldPath), this.ours.field(fieldPath));

  #binary(operator: Binary, left: unknown, right: unknown): Both {
    return new Both(
      this.inner[operator](Both.inner(left), Both.inner(right)),
      this.ours[operator](Both.ours(left), Both.ours(right)),
    );
  }
}

/** {@link FilterLaw} */
export class Filter {
  /** {@link FilterLaw}, {@link Convex} */
  static encode<B, R, T>(predicate: (q: B) => R, into: (predicate: (q: B) => R) => T) {
    return new Forwarded<JSONValue>(
      "A filter's predicate",
      "A filter's predicate must return an expression or a value.",
    ).call(
      predicate,
      into,
      (q) => new Forward(q as unknown as Built, new FilterBuilder(Filter.term)),
      (built) => [Both.inner(built), Filter.term(Both.ours(built))],
    );
  }

  /** {@link FilterLaw} */
  private static term(this: void, value: unknown): JSONValue {
    if (value instanceof Expression) return value.tree;
    if (value === undefined) return { $literal: { $undefined: null } };
    RuntimeValue.settled(value, "a filter value");
    try {
      return { $literal: RuntimeValue.convexJson(value) };
    } catch (error) {
      throw new EmbeddedInvalidArgumentError(errorMessage(error));
    }
  }
}
