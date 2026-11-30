import { ConvexError } from "convex/values";

import { record } from "../lib/record";
import type { Reads } from "../../../../docs/spec/fields/log.yaml";

/** A row a record replayed alone read outside the rows it was handed. */
export interface Miss {
  readonly table: string;
  readonly rowId: string;
}

/**
 * {@link Reads}: the throw that ends a record replayed alone once its handler read a row outside
 * the rows it was handed: every such row its run read, and the nested contexts it opened. The
 * replay's subtransaction rolls back, and its call replays the record again handed them. Its data
 * is the deployment's own, never a client's, as `embeddedUnread` is.
 */
export class Missed {
  static encode(
    this: void,
    rows: readonly Miss[],
    contexts: number,
  ): ConvexError<{
    embeddedMissed: { rows: { table: string; rowId: string }[]; contexts: number };
  }> {
    return new ConvexError({
      embeddedMissed: { rows: rows.map(({ table, rowId }) => ({ table, rowId })), contexts },
    });
  }

  static decode(this: void, error: unknown): { rows: Miss[]; contexts: number } | undefined {
    if (!(error instanceof ConvexError)) return undefined;
    const missed = record(record(error.data)?.embeddedMissed);
    const rows = missed?.rows;
    const contexts = missed?.contexts;
    if (!Array.isArray(rows) || typeof contexts !== "number") return undefined;
    const out: Miss[] = [];
    for (const row of rows) {
      const held = record(row);
      if (typeof held?.table !== "string" || typeof held.rowId !== "string") return undefined;
      out.push({ table: held.table, rowId: held.rowId });
    }
    return { rows: out, contexts };
  }
}
