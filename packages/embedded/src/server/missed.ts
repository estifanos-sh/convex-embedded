import { ConvexError } from "convex/values";

import { hostedError } from "../lib/error";
import { record } from "../lib/record";
import { Packed, type Row } from "./packed";
import type { Reads } from "../../../../docs/spec/fields/log.yaml";

export type Miss = Row;

/** {@link Reads} */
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
