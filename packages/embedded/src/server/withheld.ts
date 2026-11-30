import { hostedError } from "../lib/error";
import type { Lean, Unreturned } from "../../../../docs/spec/sync/pages.yaml";

/**
 * {@link Unreturned}, {@link Lean}: a withheld row as a page's answer carries it, to the transport's
 * caller and to the device, its table and id in one text, `table|id`, which crosses each call as a
 * string rather than an object and is what its fingerprint hashes. A table name holds no `|`:
 * Convex's `TableName::from_str` takes only identifiers, a letter or underscore and then letters,
 * digits and underscores (convex-backend `crates/convex/sync_types/src/identifier.rs`,
 * `check_valid_identifier`), so the first `|` ends it.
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
