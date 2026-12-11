import { hostedError } from "../../lib/error";
import { Paged } from "../../server/paged";
import type { HeldAnswer, HeldVerdicts } from "./answers";
import type { Reminted, Resend } from "../../../../../docs/spec/mutations/admission.yaml";
import type { Verdicts } from "../../../../../docs/spec/fields/merge.yaml";

export const LETTER = { applied: "a", reminted: "m", replaced: "r", refused: "x" } as const;

/**
 * {@link Verdicts}, {@link Resend}: a record's held verdicts as one string of a letter each, in its
 * held fields' order, so its receipt, its log and its answer inside the deployment spend a byte a
 * verdict and no array Convex bounds however many held fields the record names; the code its
 * refused ones carry once, for a record is refused under one code; and each replaced one's
 * correction by its place, one a field the record's correction wrote.
 */
export class Judged {
  static encode(this: void, held: readonly HeldAnswer[]): HeldVerdicts {
    let each = "";
    let code: string | undefined;
    const corrections: { at: number; correction: ArrayBuffer }[] = [];
    for (const [at, answer] of held.entries()) {
      each += LETTER[answer.verdict];
      if (answer.code !== undefined) {
        if (answer.verdict !== "refused" || (code !== undefined && code !== answer.code))
          throw hostedError("EMBEDDED_INVARIANT", "a record's held verdicts carry two codes");
        code = answer.code;
      }
      if (answer.correction !== undefined) corrections.push({ at, correction: answer.correction });
    }
    return {
      each,
      ...(code === undefined ? {} : { code }),
      ...(corrections.length === 0 ? {} : { corrections: Paged.encode(corrections) }),
    };
  }

  static decode(this: void, packed: HeldVerdicts): HeldAnswer[] {
    const corrections = new Map(
      Paged.decode(packed.corrections ?? []).map(({ at, correction }) => [at, correction]),
    );
    const held: HeldAnswer[] = [];
    for (const letter of packed.each) {
      const correction = corrections.get(held.length);
      switch (letter) {
        case LETTER.applied:
          held.push({ verdict: "applied" });
          break;
        case LETTER.reminted:
          held.push({ verdict: "reminted", rows: Paged.encode(Judged.#rows(packed, held.length)) });
          break;
        case LETTER.replaced:
          held.push({ verdict: "replaced", ...(correction === undefined ? {} : { correction }) });
          break;
        case LETTER.refused:
          held.push({
            verdict: "refused",
            ...(packed.code === undefined ? {} : { code: packed.code }),
          });
          break;
        default:
          throw hostedError("EMBEDDED_INVARIANT", "a held verdict is not one of a record's");
      }
    }
    return held;
  }

  /** {@link Reminted} */
  static #rows(
    this: void,
    packed: HeldVerdicts,
    at: number,
  ): { address: string[]; row: ArrayBuffer }[] {
    const rows: { address: string[]; row: ArrayBuffer }[] = [];
    let parts: Uint8Array[] = [];
    for (const entry of Paged.decode(packed.keyed ?? [])) {
      if (entry.at !== at) continue;
      parts.push(new Uint8Array(entry.row));
      if (entry.more === true) continue;
      const row = new Uint8Array(parts.reduce((sum, part) => sum + part.length, 0));
      let from = 0;
      for (const part of parts) {
        row.set(part, from);
        from += part.length;
      }
      rows.push({ address: [...entry.address], row: row.buffer });
      parts = [];
    }
    return rows;
  }
}
