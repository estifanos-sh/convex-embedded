import { hostedError } from "../../lib/error";
import type { Resend } from "../../../../../docs/spec/mutations/admission.yaml";

/** {@link Resend} */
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

  static decode(this: void, text: string): (string | null)[] {
    return text.length === 0 ? [] : text.split(",").map((id) => (id === "" ? null : id));
  }
}
