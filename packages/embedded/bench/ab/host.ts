import type { StoreBinding } from "../../src/storage/binding";
import type { Schema } from "../../src/runtime/database";
import type { Meter } from "./pairs";

/** The bench application's functions a case drives, through the host's own client. */
export interface Calls {
  mutation(name: string, args: Record<string, unknown>): Promise<unknown>;
  query(name: string, args: Record<string, unknown>): Promise<unknown>;
}

/**
 * What a host hands each case: the bench application's client over a store opened as the host's
 * product opens one, that store's binding, the runtime's tables, and the host's meter.
 */
export interface Host {
  readonly name: string;
  readonly calls: Calls;
  readonly store: StoreBinding;
  readonly schema: Schema;
  readonly meter: Meter;
  /** The items a list holds before an append is timed: the bench's `EMBEDDED_LINEAR_ITEMS`. */
  readonly items: number;
}
