import { hostedError } from "../lib/error";
import type { Reduced, Unreturned } from "../../../../docs/spec/sync/pages.yaml";

/**
 * {@link Unreturned}, {@link Reduced}: a withheld row as a page's transport answers it, its table
 * and id in one text, which crosses Convex's call as a string rather than an object. A table name
 * holds no `|` (Convex's are letters, digits and underscores), so the first one ends it.
 */
export class WithheldRow {
  static encode(this: void, table: string, rowId: string): string {
    return `${table}|${rowId}`;
  }

  static decode(this: void, text: string): { table: string; rowId: string } {
    const at = text.indexOf("|");
    if (at < 0) throw hostedError("EMBEDDED_INVARIANT", "A withheld row names no table.");
    return { table: text.slice(0, at), rowId: text.slice(at + 1) };
  }
}
