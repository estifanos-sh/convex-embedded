import type { Usage } from "../lib/limit";
import { LIMITS } from "../lib/limits";
import { Meter } from "./meter";
import type { Guarded } from "../../../../docs/spec/runtime/limits/transactions.yaml";

/** {@link Guarded} */
export class Loads {
  static readonly NONE: Loads = new Loads({});
  /** {@link Guarded} */
  static readonly SHARED = 2;

  constructor(private readonly reads: Readonly<Record<string, number>>) {}

  of(reference: unknown): Partial<Usage> {
    return { databaseQueries: this.reads[Meter.module(reference)] ?? LIMITS.callIndexRanges };
  }
}
