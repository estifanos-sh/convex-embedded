import { hostedError } from "../../lib/error";
import type { Resend } from "../../../../../docs/spec/mutations/admission.yaml";

/**
 * {@link Resend}: the hosted id each of a record's device inserts took, by its ordinal, as one
 * string joined by `,`, an insert the run made no row for empty: its device names each insert's
 * table, so a receipt keeps a record's inserts in the bytes of their ids and in no array Convex
 * bounds. A hosted id holds no `,`.
 */
export class Taken {
  static encode(this: void, inserts: readonly { ordinal: number; id: string }[]): string {
    const ids: string[] = [];
    for (const { ordinal, id } of inserts) {
      if (ordinal < ids.length)
        throw hostedError("EMBEDDED_INVARIANT", "a record's inserts out of their order");
      while (ids.length < ordinal) ids.push("");
      ids.push(id);
    }
    return ids.join(",");
  }

  /** Each insert's id by its ordinal, `null` where the run made it no row. */
  static decode(this: void, text: string): (string | null)[] {
    return text.length === 0 ? [] : text.split(",").map((id) => (id === "" ? null : id));
  }
}
