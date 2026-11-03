import { type Infer, v } from "convex/values";

import { internal } from "../_generated/api";
import { Meter } from "../meter";
import { Slice } from "../slice";
import { LIMITS } from "../../lib/limits";
import type { Id, MutationCtx, QueryCtx } from "../server";
import { Author } from "./author";
import { Lineage } from "./lineage";
import { Owed } from "./owed";
import { type Handles, type Searched, searchValidator } from "./handles";
import { Search } from "./search";
import type { Collected } from "../../../../../docs/spec/mutations/delete.yaml";
import type { Instead, Order, Slices, Waits } from "../../../../../docs/spec/fields/detached.yaml";
import type { Elsewhere } from "../../../../../docs/spec/sync/drift.yaml";

/** The rows a mutation deleted, each with the collaborative fields its table declares. */
export const deletedValidator = v.array(
  v.object({
    table: v.string(),
    rowId: v.string(),
    fields: v.array(v.string()),
    /** Where the versions of each searched text of the row go, whose settlement its delete owes. */
    search: v.optional(v.array(searchValidator)),
  }),
);

/**
 * One deleted document: its range's read and the delete's own by id, one more index range, each
 * up to a document (`Meter.room`); a delete writes no bytes (convex-backend `Writes::update`).
 */
const DELETE = {
  databaseQueries: 1,
  documentsRead: 2,
  documentsWritten: 1,
  bytesRead: 2 * LIMITS.documentBytes,
};

/** The documents a field holds, as a collection slice takes them. */
type Range = (take: number) => Promise<readonly { _id: Id<Held> }[]>;
type Held =
  | "heads"
  | "manifests"
  | "floors"
  | "sweeps"
  | "logPages"
  | "placements"
  | "swept"
  | "versions"
  | "tracks"
  | "folds"
  | "foldSpaces"
  | "ids"
  | "pageRetirements"
  | "orderPages"
  | "viewPages"
  | "rendered"
  | "admissions"
  | "kept";

/**
 * The fields of deleted rows ({@link Collected}; {@link Order}): the
 * mutation that deletes a row detaches each of its collaborative fields, and
 * a pass deletes what the field holds (a searched text's versions and marks, then its head, floor
 * and sweep, log, versions, standing tracks, fold cursors, id index and pages, placements and
 * their sweep marks, rendered rope, its hosted writer's admission, and a value a reset kept unplaced) in bounded slices, each scheduling the next.
 * The pass waits while a pin or a snapshot hold of the field stands, a record of it is queued or a
 * settlement of its search versions may still run, with nothing scheduled, until the event that
 * ends the last of them wakes it: a pin released, a hold closed, a batch placed, a `retire` run. A
 * revision holds its row's values, never a field's documents, and a restore writes them over a row
 * that stands, so no revision holds a field back. The marker (`detached`) names the field until its
 * last slice, and says whether a step is scheduled (`running`) and which (`job`), so two wakes
 * schedule one step, and a wake after a step that failed schedules another. A searched text's
 * versions are deleted through the `handles` of the app call that scheduled the step; a step whose
 * handles a deploy moved leaves the pass owed (`Owed`) to the next device call's.
 */
export class Detached {
  constructor(
    private readonly ctx: MutationCtx,
    private readonly handles: Handles | undefined,
  ) {}

  /** Detach every collaborative field of `rows`, which the calling mutation deleted. */
  async rows(rows: Infer<typeof deletedValidator>) {
    const lineages = await new Lineage(this.ctx.db).of(
      rows.map(({ table, rowId }) => ({ table, id: rowId })),
    );
    const search = new Search(this.ctx, this.handles);
    for (const [at, { table, rowId, fields, search: searched }] of rows.entries()) {
      const lineage = lineages[at] ?? rowId;
      const owed = new Set<string>();
      for (const versions of searched ?? [])
        if (await search.gone(Lineage.ref(table, lineage, versions.field), versions))
          owed.add(versions.field);
      for (const field of fields)
        await this.#start(Lineage.ref(table, lineage, field), owed.has(field));
    }
  }

  /** Schedule a step of `field`'s pass ({@link Waits}); whether it is detached ({@link Instead}). */
  async wake(field: string): Promise<boolean> {
    const marker = await this.#marker(field);
    if (marker === null) return false;
    if (marker.running) {
      const job = marker.job === undefined ? null : await this.ctx.db.system.get(marker.job);
      if (job === null || job.state.kind === "pending" || job.state.kind === "inProgress")
        return true;
    }
    if (await this.#needed(field)) {
      if (marker.running) await this.ctx.db.patch(marker._id, { running: false });
      return true;
    }
    await this.ctx.db.patch(marker._id, { running: true, job: await this.#schedule(field) });
    return true;
  }

  /** One slice of `field`'s pass ({@link Slices}), or none while something still needs the field. */
  async step(field: string): Promise<void> {
    const marker = await this.#marker(field);
    if (marker === null) return;
    const [needed, holding] = await Promise.all([this.#needed(field), this.#holding(field)]);
    if (needed || holding) {
      await this.ctx.db.patch(marker._id, { running: false });
      return;
    }
    const head = await this.ctx.db
      .query("heads")
      .withIndex("by_field", (q) => q.eq("field", field))
      .unique();
    const meter = new Meter(this.ctx);
    let collected: boolean | "spent";
    try {
      collected = await this.#collect(field, head?.search, meter);
    } catch (error) {
      // What the collection settled before the refused call stands: each settlement is whole.
      if (!Search.moved(error)) throw error;
      await Owed.add(this.ctx.db, { field });
      collected = false;
    }
    if (!collected) {
      await this.ctx.db.patch(marker._id, { running: false });
      return;
    }
    if (collected === "spent") {
      await this.ctx.db.patch(marker._id, { job: await this.#schedule(field) });
      return;
    }
    let open = Detached.#held(this.ctx.db, field).map(([, range]) => ({ range, given: 0 }));
    let work = 0;
    while (open.length > 0) {
      const room = await meter.count(
        DELETE,
        Meter.plus(Meter.STEP, { databaseQueries: open.length }),
      );
      if (room === 0 || work >= Slice.WORK) {
        await this.ctx.db.patch(marker._id, { job: await this.#schedule(field) });
        return;
      }
      let left = room;
      const reading = [];
      for (const each of open) {
        if (left === 0) break;
        const take = Math.min(Math.max(1, each.given), left);
        reading.push({ ...each, take });
        left -= take;
      }
      const taken = await Promise.all(
        reading.map(async (each) => ({ ...each, held: await each.range(each.take) })),
      );
      await Promise.all(
        taken.flatMap(({ held }) => held.map((doc) => this.ctx.db.delete(doc._id))),
      );
      const deleted = taken.reduce((sum, { held }) => sum + held.length, 0);
      work += Slice.ROW * (reading.length + deleted);
      open = [
        ...taken
          .filter(({ held, take }) => held.length === take)
          .map(({ range, given, take }) => ({ range, given: given + take })),
        ...open.slice(reading.length),
      ];
    }
    await this.ctx.db.delete(marker._id);
  }

  /**
   * `field`'s settlements run (`Search.collect`), then the versions its marks still name deleted
   * through `search`, the head's, as many a call as the transaction holds: false while a
   * settlement's job may still run, `"spent"` once the transaction holds no more.
   */
  async #collect(
    field: string,
    search: Searched | undefined,
    meter: Meter,
  ): Promise<boolean | "spent"> {
    const versions = new Search(this.ctx, this.handles);
    if (!(await versions.collect(field))) return false;
    if (search === undefined) return true;
    for (;;) {
      const count = await meter.count(Search.MARK, Meter.plus(Meter.STEP, Search.CLEAR));
      if (count === 0) return "spent";
      if (await versions.clear(field, search, count)) return true;
    }
  }

  /** The row of each of `fields` whose head stands undetached ({@link Elsewhere}), once each. */
  static async attached(
    this: void,
    db: QueryCtx["db"],
    fields: readonly string[],
  ): Promise<{ table: string; rowId: string }[]> {
    const rows = new Map<string, { table: string; rowId: string }>();
    for (const field of fields) {
      const head = await db
        .query("heads")
        .withIndex("by_field", (q) => q.eq("field", field))
        .unique();
      if (head?.table === undefined || head.rowId === undefined) continue;
      const marker = await db
        .query("detached")
        .withIndex("by_field", (q) => q.eq("field", field))
        .unique();
      if (marker === null)
        rows.set(`${head.table}\u0000${head.rowId}`, { table: head.table, rowId: head.rowId });
    }
    return [...rows.values()];
  }

  /** The tables still holding a document of `field`, its marker among them while it is detached. */
  static async kept(this: void, db: QueryCtx["db"], field: string): Promise<string[]> {
    const marker = await db
      .query("detached")
      .withIndex("by_field", (q) => q.eq("field", field))
      .unique();
    const kept = await Promise.all(
      Detached.#held(db, field).map(async ([name, range]) =>
        (await range(1)).length > 0 ? [name] : [],
      ),
    );
    return [...(marker === null ? [] : ["detached"]), ...kept.flat()];
  }

  /**
   * Detach `field`. A searched text's pass begins once the job of the settlement its deletion
   * owes ended (`waiting`): that `retire` wakes it, so the two never run at once.
   */
  async #start(field: string, waiting: boolean): Promise<void> {
    const db = this.ctx.db;
    const [marker, head] = await Promise.all([
      this.#marker(field),
      db
        .query("heads")
        .withIndex("by_field", (q) => q.eq("field", field))
        .unique(),
    ]);
    if (marker !== null) return;
    if (head === null) {
      const [rendered, kept] = await Promise.all([
        db
          .query("rendered")
          .withIndex("by_ref_and_part", (q) => q.eq("ref", field))
          .first(),
        db
          .query("kept")
          .withIndex("by_ref_and_part", (q) => q.eq("ref", field))
          .first(),
      ]);
      if (rendered === null && kept === null) return;
    }
    await db.insert(
      "detached",
      waiting || (head !== null && (await this.#pinned(field)))
        ? { field, running: false }
        : { field, running: true, job: await this.#schedule(field) },
    );
  }

  async #schedule(field: string) {
    return await this.ctx.scheduler.runAfter(0, internal.jobs.reap, {
      field,
      ...(this.handles === undefined ? {} : { handles: this.handles }),
    });
  }

  static async marked(this: void, db: QueryCtx["db"], field: string): Promise<boolean> {
    const marker = await db
      .query("detached")
      .withIndex("by_field", (q) => q.eq("field", field))
      .unique();
    return marker !== null;
  }

  async #marker(field: string) {
    return await this.ctx.db
      .query("detached")
      .withIndex("by_field", (q) => q.eq("field", field))
      .unique();
  }

  async #needed(field: string): Promise<boolean> {
    const [pinned, queued] = await Promise.all([
      this.#pinned(field),
      this.ctx.db
        .query("queue")
        .withIndex("by_field", (q) => q.eq("field", field))
        .first(),
    ]);
    return pinned || queued !== null;
  }

  async #pinned(field: string): Promise<boolean> {
    const pin = await this.ctx.db
      .query("pins")
      .withIndex("by_field_and_seq", (q) => q.eq("field", field))
      .first();
    return pin !== null;
  }

  async #holding(field: string): Promise<boolean> {
    const hold = await this.ctx.db
      .query("snapshots")
      .withIndex("by_field_and_seq", (q) => q.eq("field", field))
      .first();
    return hold !== null;
  }

  /**
   * Every range of documents `field` holds, by table, its head first, so a field a slice has begun
   * reads as gone to every path that finds it by its head.
   */
  static #held(this: void, db: QueryCtx["db"], field: string): [Held, Range][] {
    const hosted = Author.hosted(field).hex;
    return [
      [
        "heads",
        (take) =>
          db
            .query("heads")
            .withIndex("by_field", (q) => q.eq("field", field))
            .take(take),
      ],
      [
        "manifests",
        (take) =>
          db
            .query("manifests")
            .withIndex("by_field", (q) => q.eq("field", field))
            .take(take),
      ],
      [
        "floors",
        (take) =>
          db
            .query("floors")
            .withIndex("by_field_and_floor", (q) => q.eq("field", field))
            .take(take),
      ],
      [
        "sweeps",
        (take) =>
          db
            .query("sweeps")
            .withIndex("by_field", (q) => q.eq("field", field))
            .take(take),
      ],
      [
        "logPages",
        (take) =>
          db
            .query("logPages")
            .withIndex("by_field_and_last", (q) => q.eq("field", field))
            .take(take),
      ],
      [
        "placements",
        (take) =>
          db
            .query("placements")
            .withIndex("by_field_and_seq", (q) => q.eq("field", field))
            .take(take),
      ],
      [
        "swept",
        (take) =>
          db
            .query("swept")
            .withIndex("by_field_and_hex_and_counter", (q) => q.eq("field", field))
            .take(take),
      ],
      [
        "versions",
        (take) =>
          db
            .query("versions")
            .withIndex("by_field_and_seq", (q) => q.eq("field", field))
            .take(take),
      ],
      [
        "tracks",
        (take) =>
          db
            .query("tracks")
            .withIndex("by_field_and_seq", (q) => q.eq("field", field))
            .take(take),
      ],
      [
        "folds",
        (take) =>
          db
            .query("folds")
            .withIndex("by_field_and_base", (q) => q.eq("field", field))
            .take(take),
      ],
      [
        "foldSpaces",
        (take) =>
          db
            .query("foldSpaces")
            .withIndex("by_field", (q) => q.eq("field", field))
            .take(take),
      ],
      [
        "ids",
        (take) =>
          db
            .query("ids")
            .withIndex("by_field_and_writer_and_level_and_bucket_and_from", (q) =>
              q.eq("field", field),
            )
            .take(take),
      ],
      [
        "pageRetirements",
        (take) =>
          db
            .query("pageRetirements")
            .withIndex("by_field_and_retiredAt", (q) => q.eq("field", field))
            .take(take),
      ],
      [
        "orderPages",
        (take) =>
          db
            .query("orderPages")
            .withIndex("by_field_and_space_and_position_and_from", (q) => q.eq("field", field))
            .take(take),
      ],
      [
        "viewPages",
        (take) =>
          db
            .query("viewPages")
            .withIndex("by_field_and_space_and_position_and_from", (q) => q.eq("field", field))
            .take(take),
      ],
      [
        "rendered",
        (take) =>
          db
            .query("rendered")
            .withIndex("by_ref_and_part", (q) => q.eq("ref", field))
            .take(take),
      ],
      [
        "admissions",
        (take) =>
          db
            .query("admissions")
            .withIndex("by_writer", (q) => q.eq("writer", hosted))
            .take(take),
      ],
      [
        "kept",
        (take) =>
          db
            .query("kept")
            .withIndex("by_ref_and_part", (q) => q.eq("ref", field))
            .take(take),
      ],
    ];
  }
}
