import type { EmbeddedErrorCode } from "../lib/error";
import { Records } from "./chunked/records";
import { Meter } from "./meter";
import { Log, ORIGIN, type Past } from "./sequenced/log";
import type { Doc, Id, MutationCtx, QueryCtx } from "./server";
import { CLEARED, Stamp } from "./stamp";
import type { Cost, Denied, Folded, Slices } from "../../../../docs/spec/sync/reset.md";

/** The logs a reset reads before it clears, in order ({@link Folded}). */
const LOGS = ["chunkRows", "fieldLog"] as const;

/** A chunked field's wedge, whose pair names no code of the lexicon ({@link Denied}). */
const WEDGED: EmbeddedErrorCode = "EMBEDDED_INVARIANT";

/** A log row past its field's cursor: one its settle folds yet, or one of a wedged field, which
 * the reset clears unfolded, its answered records named ({@link Denied}). */
type Unfolded =
  | "waits"
  | {
      readonly row: string;
      readonly writer: string;
      readonly counters: number[];
      readonly code: string;
    };

interface Read {
  readonly field: string;
  readonly created: number;
  readonly unfolded?: Unfolded;
}

type Cursor = Past & { readonly wedged?: string };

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
          if (unfolded === "waits") {
            await ctx.db.patch("slices", progress._id, { resume: at, waits: field });
            return;
          }
          if (unfolded !== undefined) await this.#deny(field, unfolded);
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

  /** {@link Folded}, {@link Denied}: each chunk row from `after`, and where it lies past its
   * field's cursor, whether a settle folds it yet, of a field a control holds: a wedged field's
   * answered records, those past the cursor's `through` and not retracted, are denied. */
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
      const read = { field: doc.field, created: doc._creationTime };
      if (control === null) {
        yield read;
        continue;
      }
      const { ts, seq, through } = control.cursor;
      const at = doc.ts;
      const past = typeof at !== "bigint" || at > ts || (at === ts && doc.seq > seq);
      if (!past) yield read;
      else if (control.wedge === undefined) yield { ...read, unfolded: "waits" };
      else {
        const resumed = at === ts && doc.seq === seq + 1 ? through : undefined;
        const counters = Records.decode(doc.records, doc.writer)
          .records.filter(
            ({ counter, retracted }) =>
              retracted !== true && (resumed === undefined || counter > resumed),
          )
          .map(({ counter }) => counter);
        yield {
          ...read,
          unfolded: { row: doc._id, writer: doc.writer, counters, code: WEDGED },
        };
      }
    }
  }

  /** {@link Folded}, {@link Denied}: each row of the sequenced log from `after`, and where it
   * lies past its field's cursor, whether a settle folds it yet, of a field a control holds: a
   * collected field's control goes with its rows (fields/log.yaml, Collected), and a wedged
   * field's answered record, one no fold refused, is denied. */
  async *#logged(after: number): AsyncGenerator<Read> {
    const cursors = new Map<string, Cursor | null>();
    for await (const doc of this.ctx.db
      .query("fieldLog")
      .withIndex("by_creation_time", (q) => q.gte("_creationTime", after))) {
      const cursor = cursors.has(doc.field)
        ? (cursors.get(doc.field) ?? null)
        : await this.#cursor(doc.field);
      cursors.set(doc.field, cursor);
      const read = { field: doc.field, created: doc._creationTime };
      const at = Log.past(doc);
      if (cursor === null || !(at.ts > cursor.ts || (at.ts === cursor.ts && at.seq > cursor.seq)))
        yield read;
      else if (cursor.wedged === undefined) yield { ...read, unfolded: "waits" };
      else if (doc.refused !== true)
        yield {
          ...read,
          unfolded: {
            row: doc._id,
            writer: doc.writer,
            counters: [doc.counter],
            code: cursor.wedged,
          },
        };
      else yield read;
    }
  }

  /** The cursor of `field`'s folds, and the code of a wedge holding it; `null` where no control
   * holds it. */
  async #cursor(field: string): Promise<Cursor | null> {
    const { db } = this.ctx;
    const control = await db
      .query("fieldControl")
      .withIndex("by_field", (q) => q.eq("field", field))
      .first();
    if (control === null) return null;
    const root = await db
      .query("fieldRoots")
      .withIndex("by_field", (q) => q.eq("field", field))
      .first();
    const past = root === null ? ORIGIN : Log.past(root.upTo);
    return control.failure === undefined ? past : { ...past, wedged: control.failure.code };
  }

  /** {@link Denied}: `unfolded`'s records, once however often a slice reads its row again. */
  async #deny(
    field: string,
    { row, writer, counters, code }: Exclude<Unfolded, "waits">,
  ): Promise<void> {
    const { db } = this.ctx;
    if (counters.length === 0) return;
    if (
      (await db
        .query("denials")
        .withIndex("by_row", (q) => q.eq("row", row))
        .first()) !== null
    )
      return;
    await db.insert("denials", { row, writer, field, counters, code });
  }

  /** {@link Denied}: the records of `writer` (hex) resets cleared unfolded, by field. */
  static async denied(
    this: void,
    db: QueryCtx["db"],
    writer: string,
  ): Promise<{ field: string; counter: number; code: string }[]> {
    const out = [];
    for await (const { field, counters, code } of db
      .query("denials")
      .withIndex("by_writer", (q) => q.eq("writer", writer)))
      for (const counter of counters) out.push({ field, counter, code });
    return out;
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
