import type { Usage } from "../lib/limit";
import { LIMITS } from "../lib/limits";
import { compare } from "../lib/compare";
import { Meter } from "./meter";
import type { Guarded } from "../../../../docs/spec/runtime/limits/transactions.yaml";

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

  /** {@link Guarded}: the context reads the build counted for `module`, 0 where it counted none. */
  context(module: string): number {
    return this.reads[module] ?? 0;
  }

  at(module: string): number | undefined {
    return this.#at.get(module);
  }

  /** {@link Guarded} */
  get bytes(): number {
    return Math.ceil(this.#at.size / 8);
  }
}
