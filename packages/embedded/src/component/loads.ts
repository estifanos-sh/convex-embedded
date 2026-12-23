import type { TransactionLimits } from "convex/server";

import { inadmissible } from "../lib/error";
import { Limit, type Usage } from "../lib/limit";
import { LIMITS } from "../lib/limits";
import { compare } from "../lib/compare";
import { Meter } from "./meter";
import type { Guarded } from "../../../../docs/spec/runtime/limits/transactions.yaml";
import type { Load } from "../../../../docs/spec/runtime/meta.yaml";

/** {@link Guarded} */
export class Loads {
  static readonly NONE: Loads = new Loads({});
  /** {@link Guarded} */
  static readonly SHARED = 2;
  /** {@link Guarded} */
  readonly #at: ReadonlyMap<string, number>;

  constructor(private readonly reads: Readonly<Record<string, number>>) {
    this.#at = new Map(
      Object.keys(reads)
        .sort(compare)
        .map((module, at) => [module, at]),
    );
  }

  of(reference: unknown): Partial<Usage> {
    return { databaseQueries: this.reads[Meter.module(reference)] ?? LIMITS.callIndexRanges };
  }

  /** {@link Guarded} */
  context(module: string): number {
    return this.reads[module] ?? 0;
  }

  /** {@link Load} */
  past(module: string, limits: TransactionLimits | undefined): TransactionLimits | undefined {
    const handed = limits?.databaseQueries;
    if (handed === undefined) return limits;
    const left = handed - this.context(module);
    if (left < 0) throw inadmissible("limitExceeded", Limit.text("databaseQueries", handed));
    return { ...limits, databaseQueries: left };
  }

  at(module: string): number | undefined {
    return this.#at.get(module);
  }

  /** {@link Guarded} */
  get bytes(): number {
    return Math.ceil(this.#at.size / 8);
  }
}
