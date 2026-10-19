import type { Schema } from "../../src/runtime/tables";
import type { Meter } from "./pairs";

/** The bench application's functions a case drives, through the host's own client. */
export interface Calls {
  mutation(name: string, args: Record<string, unknown>): Promise<unknown>;
  query(name: string, args: Record<string, unknown>): Promise<unknown>;
  /** Watches the query until the returned stop is called, handing `onUpdate` each answer. */
  watch(
    name: string,
    args: Record<string, unknown>,
    onUpdate?: (value: unknown) => void,
  ): () => void;
}

/**
 * What a host hands each case: the bench application's client over a store opened as the host's
 * product opens one, a row's document as that store holds it, the runtime's tables, and the
 * host's meter.
 */
export interface Host {
  readonly name: string;
  readonly calls: Calls;
  /** The document of the row `id` of the store's table `table`, or `null`. */
  read(table: string, id: string): Promise<unknown>;
  readonly schema: Schema;
  readonly meter: Meter;
  /** The items a list holds before an append is timed: the bench's `EMBEDDED_LINEAR_ITEMS`. */
  readonly items: number;
}
