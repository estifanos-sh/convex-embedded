import type { Usage } from "../lib/limit";
import { LIMITS } from "../lib/limits";
import { Meter } from "./meter";
import type { Guarded } from "../../../../docs/spec/runtime/limits/transactions.yaml";

/**
 * {@link Guarded}: what a nested call holds back as it starts, by the module it reaches: the
 * index ranges that module's reused context adds to the transaction, as the build counted them
 * from the bundle Convex deploys (`bundler/contexts.ts`) into the generated `_embedded/`, keyed by
 * the module a reference names ({@link Meter.module}); a call's load (`callIndexRanges`) where
 * the build counted none.
 */
export class Loads {
  static readonly NONE: Loads = new Loads({});

  constructor(private readonly reads: Readonly<Record<string, number>>) {}

  /** What a call of `reference` holds back as it starts. */
  of(reference: unknown): Partial<Usage> {
    return { databaseQueries: this.reads[Meter.module(reference)] ?? LIMITS.callIndexRanges };
  }
}
