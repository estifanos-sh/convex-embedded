import { UNFOLDED } from "./chunked/version";
import { Meter } from "./meter";
import { Log, ORIGIN, type Past } from "./sequenced/log";
import type { Doc, Id, MutationCtx, QueryCtx } from "./server";
import { CLEARED, Stamp } from "./stamp";
import type { Cost, Folded, Slices } from "../../../../docs/spec/sync/reset.md";

/** The logs a reset reads before it clears, in order ({@link Folded}). */
const LOGS = ["chunkRows", "fieldLog"] as const;

interface Read {
  readonly field: string;
  readonly created: number;
  readonly unfolded: boolean;
}

/** {@link Slices} */
export class Reset {
  constructor(private readonly ctx: MutationCtx) {}

  /** {@link Cost}, {@link Folded} */
  async step(stamp: Id<"contracts">, slice: number): Promise<void> {
    const { ctx } = this;
    const row = await ctx.db.query("contracts").first();
    if (row?._id !== stamp || !row.resetting) return;
    const progress = await Stamp.progress(ctx.db, stamp);
    if (progress?.slice !== slice) return;
    const meter = new Meter(ctx);
    const { resume } = progress;
    const line = Meter.plus(Meter.STEP, Meter.LINE);
    if (resume === undefined || resume.read === true) {
      const from = Math.max(
        0,
        LOGS.findIndex((log) => log === resume?.table),
      );
      for (const log of LOGS.slice(from)) {
        const after = log === resume?.table ? resume.after : 0;
        const rows = log === "chunkRows" ? this.#chunked(after) : this.#logged(after);
        for await (const { field, created, unfolded } of rows) {
          const at = { table: log, after: created, read: true } as const;
          if (unfolded) {
            await ctx.db.patch("slices", progress._id, { resume: at, waits: field });
            return;
          }
          if ((await meter.shortfall(line)) !== undefined) {
            await Stamp.start(ctx, at);
            return;
          }
        }
      }
    }
    const cleared = resume?.read === true ? undefined : resume;
    // A table no longer cleared (a deploy between two slices) resumes nowhere: the slice reads all.
    const from = Math.max(
      0,
      CLEARED.findIndex((table) => table === cleared?.table),
    );
    for (const table of CLEARED.slice(from)) {
      const after = table === cleared?.table ? cleared.after : 0;
      for await (const doc of ctx.db
        .query(table)
        .withIndex("by_creation_time", (q) => q.gte("_creationTime", after))) {
        await ctx.db.delete(doc._id);
        if ((await meter.shortfall(line)) !== undefined) {
          await Stamp.start(ctx, { table, after: doc._creationTime });
          return;
        }
      }
    }
    await ctx.db.patch("contracts", row._id, { resetting: false });
  }

  /** {@link Folded}: each chunk row from `after`, and whether it lies past its field's cursor, of
   * a field no wedge holds. */
  async *#chunked(after: number): AsyncGenerator<Read> {
    const controls = new Map<string, Doc<"chunkHeads"> | null>();
    for await (const doc of this.ctx.db
      .query("chunkRows")
      .withIndex("by_creation_time", (q) => q.gte("_creationTime", after))) {
      const control = controls.has(doc.field)
        ? (controls.get(doc.field) ?? null)
        : await this.ctx.db
            .query("chunkHeads")
            .withIndex("by_field", (q) => q.eq("field", doc.field))
            .first();
      controls.set(doc.field, control);
      const { ts, seq } = control?.cursor ?? UNFOLDED;
      const at = doc.ts;
      const unfolded =
        control?.wedge === undefined &&
        (typeof at !== "bigint" || at > ts || (at === ts && doc.seq > seq));
      yield { field: doc.field, created: doc._creationTime, unfolded };
    }
  }

  /** {@link Folded}: each row of the sequenced log from `after`, and whether it lies past its
   * field's cursor, of a field a control holds unwedged: a collected field's control goes with
   * its rows (fields/log.yaml, Collected). */
  async *#logged(after: number): AsyncGenerator<Read> {
    const cursors = new Map<string, Past | null>();
    for await (const doc of this.ctx.db
      .query("fieldLog")
      .withIndex("by_creation_time", (q) => q.gte("_creationTime", after))) {
      const cursor = cursors.has(doc.field)
        ? (cursors.get(doc.field) ?? null)
        : await this.#cursor(doc.field);
      cursors.set(doc.field, cursor);
      const at = Log.past(doc);
      const unfolded =
        cursor !== null && (at.ts > cursor.ts || (at.ts === cursor.ts && at.seq > cursor.seq));
      yield { field: doc.field, created: doc._creationTime, unfolded };
    }
  }

  /** The cursor of `field`'s folds, or `null` where no control holds it or a wedge does. */
  async #cursor(field: string): Promise<Past | null> {
    const { db } = this.ctx;
    const control = await db
      .query("fieldControl")
      .withIndex("by_field", (q) => q.eq("field", field))
      .first();
    if (control === null || control.failure !== undefined) return null;
    const root = await db
      .query("fieldRoots")
      .withIndex("by_field", (q) => q.eq("field", field))
      .first();
    return root === null ? ORIGIN : Log.past(root.upTo);
  }

  /**
   * {@link Folded}: whether a settle folds, which it does under any stamp until a reset's clearing
   * begins, and the slice waiting on the fold of `field`, which the settle's commit schedules
   * again ({@link wake}).
   */
  static async settles(
    this: void,
    db: QueryCtx["db"],
    field: string,
  ): Promise<{ folds: boolean; waits?: Doc<"slices"> }> {
    const reset = await Reset.waiting(db);
    return reset.waits?.waits === field ? reset : { folds: reset.folds };
  }

  /** {@link Folded}: whether a settle or a collecting pass runs, and the slice waiting, on any
   * field. */
  static async waiting(
    this: void,
    db: QueryCtx["db"],
  ): Promise<{ folds: boolean; waits?: Doc<"slices"> }> {
    const row = await Stamp.row(db);
    if (row?.resetting !== true) return { folds: true };
    const progress = await Stamp.progress(db, row._id);
    if (progress?.resume !== undefined && progress.resume.read !== true) return { folds: false };
    return progress?.waits === undefined ? { folds: true } : { folds: true, waits: progress };
  }

  /** {@link Folded}: the slice after `waits`, which reads again the row it stopped at. */
  static async wake(this: void, ctx: MutationCtx, waits: Doc<"slices"> | undefined): Promise<void> {
    if (waits !== undefined) await Stamp.start(ctx, waits.resume);
  }
}
