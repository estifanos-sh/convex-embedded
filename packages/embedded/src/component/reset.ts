import { CURRENT_WIRE_CONTRACT_ID } from "../contract/wire";
import { internal } from "./_generated/api";
import { Meter } from "./meter";
import { type Handles, Search } from "./sequenced/search";
import type { Doc, Id, MutationCtx, QueryCtx } from "./server";
import type { Passed } from "../../../../docs/spec/search/handles.yaml";
import type { Slices } from "../../../../docs/spec/sync/reset.md";

/**
 * Every table holding state a wire contract wrote, heads first, so a field a slice has begun reads
 * as gone to every path that finds it by its head. The rows a contract does not shape stay: a
 * row's lineage (`insertions`, `mints`, `minters`, and its lineage in `rendered`), the revisions,
 * the deployment's secret (`keys`), the row-sync epoch and the driver's row (`sequencers`).
 */
const CLEARED = [
  "heads",
  "searchDuties",
  "searchMarks",
  "rendered",
  "floors",
  "sweeps",
  "detached",
  "owed",
  "snapshots",
  "pins",
  "queueNames",
  "queue",
  "records",
  "placements",
  "logPages",
  "versions",
  "tracks",
  "folds",
  "foldSpaces",
  "ids",
  "pageRetirements",
  "orderPages",
  "viewPages",
  "admissions",
  "receipts",
  "ancestry",
  "members",
  "pages",
  "redemptions",
  "uploads",
  "passes",
  "joinFields",
  "joinCheckpoints",
  "joinRows",
  "joinValues",
  "joinParts",
  "joinEffects",
  "joins",
] as const;

type Cleared = (typeof CLEARED)[number];

/**
 * The reset of the component's state to the wire contract this build speaks ({@link Slices}): metered slices, each a mutation that deletes what its meter allows and schedules the
 * next, until no table it clears holds a row. A slice that stops inside a table leaves the rest for
 * the next to find by the same read, so no cursor is kept, and a release that lands while it runs
 * changes nothing but the contract its last slice stamps. The stamp names the slice scheduled
 * (`job`), so a call that finds that slice failed schedules another. Each slice deletes a searched
 * text's versions through the `handles` the call that scheduled it was handed ({@link Passed}), never through any the state it clears names.
 */
export class Reset {
  constructor(
    private readonly ctx: MutationCtx,
    private readonly handles: Handles | undefined,
  ) {}

  /** Whether no table the reset clears holds a row: one read of each. */
  static async empty(this: void, db: QueryCtx["db"]): Promise<boolean> {
    for (const table of CLEARED) if ((await Reset.#first(db, table)) !== null) return false;
    return true;
  }

  /** Schedules the next slice, naming it on the stamp. */
  static async start(this: void, ctx: MutationCtx, handles: Handles | undefined): Promise<void> {
    const row = await ctx.db.query("contracts").first();
    if (row === null) return;
    const job = await ctx.scheduler.runAfter(
      0,
      internal.contracts.step,
      handles === undefined ? {} : { handles },
    );
    await ctx.db.patch("contracts", row._id, { job });
  }

  /**
   * Whether the reset runs with no slice to run next: the one the stamp names failed, was
   * canceled, or is gone. A query reading it is run again when that slice's state moves.
   */
  static async stalled(this: void, db: QueryCtx["db"]): Promise<boolean> {
    const row = await db.query("contracts").first();
    if (row === null || !row.resetting) return false;
    const job = row.job === undefined ? null : await db.system.get(row.job);
    return job === null || (job.state.kind !== "pending" && job.state.kind !== "inProgress");
  }

  /** Schedules a slice again when the reset has stalled. */
  static async revive(this: void, ctx: MutationCtx, handles: Handles | undefined): Promise<void> {
    if (await Reset.stalled(ctx.db)) await Reset.start(ctx, handles);
  }

  /**
   * One slice; the last stamps the state current. Each table is walked by one query, deleting as
   * it reads: a query begun again after deletes in the same transaction would scan again every row
   * they removed.
   */
  async step(): Promise<void> {
    const ctx = this.ctx;
    const row = await ctx.db.query("contracts").first();
    if (row === null || !row.resetting) return;
    const meter = new Meter(ctx);
    const search = new Search(ctx, this.handles);
    for (const table of CLEARED)
      for await (const doc of Reset.#query(ctx.db, table)) {
        if (await meter.spent()) return await Reset.start(ctx, this.handles);
        // A head's or a settlement's versions go with the field's marks; a mark left once both
        // are gone names a version already deleted.
        if ("search" in doc && doc.search !== undefined && "field" in doc) {
          if (!(await meter.reserve(Meter.CALL))) return await Reset.start(ctx, this.handles);
          await search.clear(doc.field, doc.search);
        }
        await ctx.db.delete(table, doc._id);
      }
    await ctx.db.replace("contracts", row._id, {
      wire: CURRENT_WIRE_CONTRACT_ID,
      resetting: false,
    });
  }

  /**
   * The rows of `table` the reset clears: of `rendered` only a field's parts and starts
   * (`by_ref_and_part` from the least `ref`, which a row's lineage lacks).
   */
  static #query(
    this: void,
    db: QueryCtx["db"],
    table: Cleared,
  ): AsyncIterable<Doc<Cleared> & { _id: Id<Cleared> }> {
    if (table === "rendered")
      return db.query("rendered").withIndex("by_ref_and_part", (q) => q.gte("ref", ""));
    return db.query(table);
  }

  static async #first(
    this: void,
    db: QueryCtx["db"],
    table: Cleared,
  ): Promise<(Doc<Cleared> & { _id: Id<Cleared> }) | null> {
    if (table === "rendered")
      return await db
        .query("rendered")
        .withIndex("by_ref_and_part", (q) => q.gte("ref", ""))
        .first();
    return await db.query(table).first();
  }
}
