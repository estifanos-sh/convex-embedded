import { ConvexError, type Infer, v } from "convex/values";

import type { QueryCtx } from "../server";
import { Replicas } from "./replicas";
import type { Snapshot } from "../../../../../docs/spec/fields/feeds.yaml";

/** A run of consecutive counters, `low` through `high`. */
export const runValidator = v.object({ low: v.number(), high: v.number() });
export type Run = Infer<typeof runValidator>;

/**
 * Which of a replica's pending records of a field a snapshot at the head holds
 * ({@link Snapshot}): each one merged or Head'ed and placed. A record is admitted in its
 * replica's counter order, so one past `readyThrough` is not; one at or below it whose receipt has
 * retired was acknowledged by its device, which settles a refusal or a `none` in the transaction
 * that takes its answer, so one still pending was merged or Head'ed, and queued in every field it
 * carries. A field's queue is placed in the order its records were queued, a writer's in counter
 * order, so the snapshot holds each of those below the writer's first record still queued, and none
 * from it on.
 */
export class Held {
  /** The runs of `pending`, ascending and disjoint, that the head holds. */
  static async of(
    this: void,
    db: QueryCtx["db"],
    field: string,
    hex: string,
    pending: readonly Run[],
  ): Promise<Run[]> {
    Held.#check(pending);
    const first = pending[0];
    const last = pending.at(-1);
    if (first === undefined || last === undefined) return [];
    const [row, queued] = await Promise.all([
      Replicas.row(db, hex),
      db
        .query("queue")
        .withIndex("by_field_and_hex_and_counter", (q) =>
          q.eq("field", field).eq("hex", hex).gte("counter", first.low),
        )
        .first(),
    ]);
    const through = Math.min(
      row?.readyThrough ?? -1,
      queued === null ? last.high : queued.counter - 1,
    );
    if (through < first.low) return [];
    const receipts = await db
      .query("receipts")
      .withIndex("by_writer_and_counter", (q) =>
        q.eq("writer", hex).gte("counter", first.low).lte("counter", through),
      )
      .collect();
    const gaps = receipts
      .filter(({ outcome }) => outcome !== "merge" && outcome !== "head")
      .map(({ counter }) => counter);
    const held: Run[] = [];
    let gap = 0;
    for (const { low, high: end } of pending) {
      const high = Math.min(end, through);
      if (high < low) break;
      let from = low;
      for (let at = gaps[gap]; at !== undefined && at <= high; at = gaps[++gap]) {
        if (at < from) continue;
        if (at > from) held.push({ low: from, high: at - 1 });
        from = at + 1;
      }
      if (from <= high) held.push({ low: from, high });
    }
    return held;
  }

  static #check(this: void, pending: readonly Run[]): void {
    let last = -1;
    for (const { low, high } of pending) {
      if (!Number.isSafeInteger(low) || !Number.isSafeInteger(high) || low <= last || high < low)
        throw new ConvexError({
          code: "EMBEDDED_INVALID_ARGUMENT",
          message: "a snapshot's pending records are runs of counters, ascending and disjoint",
        });
      last = high;
    }
  }
}
