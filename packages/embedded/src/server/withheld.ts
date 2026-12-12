import { hostedError } from "../lib/error";
import type { Lean, Unreturned } from "../../../../docs/spec/sync/pages.yaml";

/** {@link Unreturned}, {@link Lean} */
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
