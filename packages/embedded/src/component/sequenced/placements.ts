import { Meter } from "../meter";
import type { MutationCtx, QueryCtx } from "../server";

/** Where each replica record's write of a field was placed (`placements`). */
export class Placements {
  constructor(private readonly db: QueryCtx["db"]) {}

  /**
   * The seq of `hex`'s newest entry in `field` among its records below counter `below`, or 0
   * before any. Every record of the writer the sequencer places meanwhile is at or past `below`,
   * so nothing it writes lands in what this reads.
   */
  async tail(field: string, hex: string, below: number): Promise<number> {
    const placed = await this.db
      .query("placements")
      .withIndex("by_field_and_hex_and_counter", (q) =>
        Number.isFinite(below)
          ? q.eq("field", field).eq("hex", hex).lt("counter", below)
          : q.eq("field", field).eq("hex", hex),
      )
      .order("desc")
      .first();
    return placed?.seq ?? 0;
  }

  /**
   * The seqs of `hex`'s entries in `field` past `after`, among its records below counter
   * `below`, oldest first: the writer's own entries a `B` folds past its base through its tail,
   * found without reading the other writers' entries between them.
   */
  async past(field: string, hex: string, below: number, after: number): Promise<number[]> {
    const seqs: number[] = [];
    for await (const placed of this.db
      .query("placements")
      .withIndex("by_field_and_hex_and_counter", (q) =>
        Number.isFinite(below)
          ? q.eq("field", field).eq("hex", hex).lt("counter", below)
          : q.eq("field", field).eq("hex", hex),
      )
      .order("desc")) {
      if (placed.seq <= after) break;
      seqs.push(placed.seq);
    }
    return seqs.reverse();
  }

  /**
   * The lowest seq a branch of `hex` in `field` loads from for a record standing at or past
   * `seq`: `seq`, or lower, where an entry of the writer placed past it stands on an older base,
   * which a `B` folds with the entries placed past that base in turn (§4.4's fixpoint). Read in
   * ranges that double, each only while `meter` holds room for it past a step's reserve; nothing
   * once it does not, and the caller tries again in a later transaction.
   */
  async floor(field: string, hex: string, seq: number, meter: Meter): Promise<number | undefined> {
    let floor = seq;
    let below = Number.POSITIVE_INFINITY;
    for (let size = 2; ; size *= 2) {
      const left = await meter.residual(Meter.STEP);
      const take = Math.min(size, left.documentsRead);
      if (left.databaseQueries < 1 || take < 1) return undefined;
      const page = await this.db
        .query("placements")
        .withIndex("by_field_and_hex_and_counter", (q) =>
          Number.isFinite(below)
            ? q.eq("field", field).eq("hex", hex).lt("counter", below)
            : q.eq("field", field).eq("hex", hex),
        )
        .order("desc")
        .take(take);
      for (const placed of page) {
        if (placed.seq <= floor) return floor;
        floor = Math.min(floor, placed.base);
        below = placed.counter;
      }
      if (page.length < take) return floor;
    }
  }

  /** Record where a batch placed each replica record's write of `field`. */
  static async write(
    this: void,
    db: MutationCtx["db"],
    field: string,
    placed: readonly {
      readonly hex: string;
      readonly counter: number;
      readonly seq: number;
      readonly base: number;
    }[],
  ): Promise<void> {
    await Promise.all(placed.map((at) => db.insert("placements", { field, ...at })));
  }

  /**
   * Collect the placements of `field` below its floor, as many as `meter` leaves room for: the
   * log below it is gone, so no `B` folds them.
   */
  static async sweep(
    this: void,
    db: MutationCtx["db"],
    field: string,
    floor: number,
    meter: Meter,
  ): Promise<void> {
    const dead = await db
      .query("placements")
      .withIndex("by_field_and_seq", (q) => q.eq("field", field).lt("seq", floor))
      .take(await meter.room(Number.POSITIVE_INFINITY));
    await Promise.all(dead.map((placed) => db.delete(placed._id)));
  }
}
