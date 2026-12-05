import { ConvexError } from "convex/values";

import { record } from "../lib/record";
import type { Deferred, Holding } from "../../../../docs/spec/fields/log.yaml";

/** A row by its table and id. */
type Row = { table: string; rowId: string };

/**
 * {@link Deferred}, {@link Holding}: the throw that ends a record's replay once its run renders a
 * row of a held field it names and its call has not tried that row's hold, or writes any column of
 * a row its call tried and its trial does not hold, or a plain column of one an earlier record's
 * held write deferred, its own run's or a nested call's: the hold folds at the call's end, after
 * the run commits, with every column the call's records left in the row, so a hold that would not
 * finish there would leave the record's held rows, or an earlier record's, to the settle beside
 * committed effects. It names the record's place in its run and the tried rows it wrote, the run's
 * transaction rolls back, and the call tries the hold before it runs the record again. Its data is
 * the deployment's own, never a client's, as `embeddedOvertaken` is.
 */
export class Unjudged {
  static encode(
    this: void,
    at: number,
    rows: readonly Row[] = [],
  ): ConvexError<{ embeddedUnjudged: number; rows: Row[] }> {
    return new ConvexError({ embeddedUnjudged: at, rows: [...rows] });
  }

  static decode(this: void, error: unknown): { at: number; rows: Row[] } | undefined {
    if (!(error instanceof ConvexError)) return undefined;
    const data = record(error.data);
    const at = data?.embeddedUnjudged;
    if (typeof at !== "number") return undefined;
    const listed: unknown = data?.rows;
    const rows = Array.isArray(listed)
      ? listed.flatMap((each: unknown) => {
          const row = record(each);
          return typeof row?.table === "string" && typeof row.rowId === "string"
            ? [{ table: row.table, rowId: row.rowId }]
            : [];
        })
      : [];
    return { at, rows };
  }
}
