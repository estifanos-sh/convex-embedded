import { ConvexError } from "convex/values";

import { hostedError } from "../lib/error";
import { record } from "../lib/record";
import { Packed, type Row } from "./packed";
import type { Reads } from "../../../../docs/spec/fields/log.yaml";

/** A row a record replayed alone read outside the rows it was handed. */
export type Miss = Row;

/**
 * {@link Reads}: the throw that ends a record replayed alone once its handler read a row outside
 * the rows it was handed: every such row its run read, {@link Packed}, and the nested contexts it
 * opened. The replay's subtransaction rolls back, and its call replays the record again handed
 * them. Its data is the deployment's own, never a client's, as `embeddedUnread` is.
 */
export class Missed {
  static encode(
    this: void,
    rows: readonly Miss[],
    contexts: number,
  ): ConvexError<{ embeddedMissed: { rows: string; contexts: number } }> {
    return new ConvexError({ embeddedMissed: { rows: Packed.encode(rows), contexts } });
  }

  static decode(this: void, error: unknown): { rows: Miss[]; contexts: number } | undefined {
    if (!(error instanceof ConvexError)) return undefined;
    const missed = record(record(error.data)?.embeddedMissed);
    const rows = missed?.rows;
    const contexts = missed?.contexts;
    if (typeof rows !== "string" || typeof contexts !== "number") return undefined;
    const unpacked = Packed.decode(rows);
    if (unpacked === undefined)
      throw hostedError("EMBEDDED_INVARIANT", "a replay's misses unpacked");
    return { rows: unpacked, contexts };
  }
}
