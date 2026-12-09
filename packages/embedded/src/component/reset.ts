import type { EmbeddedErrorCode } from "../lib/error";
import { Records } from "./chunked/records";
import { Meter } from "./meter";
import { Controls } from "./sequenced/controls";
import { Log, ORIGIN, type Past } from "./sequenced/log";
import { View } from "./sequenced/view";
import { Writer } from "../sequence/id";
import type { Doc, Id, MutationCtx, QueryCtx } from "./server";
import { CLEARED, Stamp, type Waited } from "./stamp";
import type { Parked } from "./stamped";
import type { Cost, Denied, Folded, Ids, Slices } from "../../../../docs/spec/sync/reset.md";

/** The logs a reset reads before it clears, in order ({@link Folded}): the markers last, once
 * every fold that could flip a record ran. */
const LOGS = ["chunkRows", "fieldLog", "chunkMarkers"] as const;

/** A chunked field's wedge, whose pair names no code of the lexicon ({@link Denied}). */
const WEDGED: EmbeddedErrorCode = "EMBEDDED_INVARIANT";
/** A sequenced log's refused row, which its device keeps as `rejected` (fields/log.yaml,
 * Flipped). */
const FLIPPED: EmbeddedErrorCode = "EMBEDDED_REJECTED";

/** One answered record the reset clears untold, and its code ({@link Denied}). */
interface Denial {
  readonly counter: number;
  readonly code: string;
}

/** A log row past its field's cursor that a settle folds yet, waiting on that settle, or one whose
 * answered records the reset clears with no device told: a wedged field's, or a flip its device
 * has not read ({@link Denied}). */
type Unfolded =
  | { readonly waits: Waited }
  | {
      readonly row: string;
      readonly writer: string;
      readonly records: readonly Denial[];
    };

interface Read {
  readonly field: string;
  readonly created: number;
  readonly unfolded?: Unfolded;
}

type Cursor = Past & { readonly table: string; readonly rowId: string; readonly wedged?: string };

/** {@link Slices} */
export class Reset {
  constructor(private readonly ctx: MutationCtx) {}

  /** {@link Cost}, {@link Folded}, {@link Ids} */
  async step(stamp: Id<"contracts">, slice: number): Promise<void> {
    const { ctx } = this;
    const row = await ctx.db.query("contracts").first();
    if (row?._id !== stamp || row.status.kind !== "reset") return;
    const progress = await Stamp.progress(ctx.db, stamp);
    if (progress?.slice !== slice || progress.status.kind === "remint") return;
    const meter = new Meter(ctx);
    const resume = Stamp.resume(progress.status);
    let index = resume?.index ?? 0;
    const kept = (): { index?: number } => (index === 0 ? {} : { index });
    const line = Meter.plus(Meter.STEP, Meter.LINE);
    if (resume === undefined || resume.kind === "read") {
      const from = Math.max(
        0,
        LOGS.findIndex((log) => log === resume?.table),
      );
      for (const log of LOGS.slice(from)) {
        const after = log === resume?.table ? resume.after : 0;
        const rows =
          log === "chunkRows"
            ? this.#chunked(after)
            : log === "fieldLog"
              ? this.#logged(after)
              : this.#marked(after);
        for await (const { field, created, unfolded } of rows) {
          const at = { kind: "read", table: log, after: created, ...kept() } as const;
          if (unfolded !== undefined && "waits" in unfolded) {
            await Stamp.park(ctx, at, field, unfolded.waits);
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
    const cleared = resume?.kind === "clear" ? resume : undefined;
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
        if ("writers" in doc) index = Math.max(index, doc.writers);
        if ("clocks" in doc) await Reset.#clock(ctx, doc.field, doc.clocks);
        await ctx.db.delete(doc._id);
        if ((await meter.shortfall(line)) !== undefined) {
          await Stamp.start(ctx, { kind: "clear", table, after: doc._creationTime, ...kept() });
          return;
        }
      }
    }
    const last = await ctx.db.query("minted").first();
    const minted = Math.max(index, last === null ? 0 : last.index + 1);
    if (last === null) await ctx.db.insert("minted", { index: minted });
    else await ctx.db.patch("minted", last._id, { index: minted });
    await Stamp.start(ctx, {
      kind: "remint",
      table: "",
      after: 0,
      ...(minted === 0 ? {} : { index: minted }),
    });
  }

  /** {@link Ids}: the deployment's greatest clock in the field `ref` clears, kept past it. */
  static async #clock(
    this: void,
    ctx: MutationCtx,
    field: string,
    clocks: ArrayBuffer,
  ): Promise<void> {
    const clock = View.decode(clocks).get(Writer.deployment().hex);
    if (clock === 0) return;
    const kept = await ctx.db
      .query("fieldClocks")
      .withIndex("by_field", (q) => q.eq("field", field))
      .unique();
    if (kept === null) await ctx.db.insert("fieldClocks", { field, clock });
    else if (kept.clock < clock) await ctx.db.patch("fieldClocks", kept._id, { clock });
  }

  /** {@link Folded}, {@link Denied}: each chunk row from `after`, and where it lies past its
   * field's cursor, whether a settle folds it yet, of a field a control holds: a wedged field's
   * answered records, those past the cursor's `through` and not retracted, are denied. */
  async *#chunked(after: number): AsyncGenerator<Read> {
    const controls = new Map<string, Doc<"chunkHeads"> | null>();
    const failures = new Map<string, string | undefined>();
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
      const row = `${control.table}\u0000${control.rowId}`;
      if (!failures.has(row))
        failures.set(
          row,
          Controls.failure(await new Controls(this.ctx.db).row(control.table, control.rowId))?.code,
        );
      const wedged = failures.get(row);
      if (!past) yield read;
      else if (wedged === undefined)
        yield {
          ...read,
          unfolded: {
            waits: {
              kind: "chunked",
              table: control.table,
              rowId: control.rowId,
              name: control.name,
            },
          },
        };
      else {
        const resumed = at === ts && doc.seq === seq + 1 ? through : undefined;
        const records = Records.decode(doc.records, doc.writer)
          .records.filter(
            ({ counter, retracted }) =>
              retracted !== true && (resumed === undefined || counter > resumed),
          )
          .map(({ counter }) => ({ counter, code: WEDGED }));
        yield { ...read, unfolded: { row: doc._id, writer: doc.writer, records } };
      }
    }
  }

  /** {@link Folded}, {@link Denied}: each row of the sequenced log from `after`, and where it
   * lies past its field's cursor, whether a settle folds it yet, of a field a control holds: a
   * collected field's control goes with its rows (fields/log.yaml, Collected), a wedged field's
   * answered record, one no fold refused, is denied with the wedge's code, and a refused row,
   * which its device reads only from this log, with `EMBEDDED_REJECTED`. */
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
      const denied = (code: string): Read => ({
        ...read,
        unfolded: { row: doc._id, writer: doc.writer, records: [{ counter: doc.counter, code }] },
      });
      const at = Log.past(doc);
      if (doc.verdict === "refused") yield denied(FLIPPED);
      else if (
        cursor === null ||
        !(at.ts > cursor.ts || (at.ts === cursor.ts && at.seq > cursor.seq))
      )
        yield read;
      else if (cursor.wedged === undefined)
        yield {
          ...read,
          unfolded: { waits: { kind: "logged", table: cursor.table, rowId: cursor.rowId } },
        };
      else yield denied(cursor.wedged);
    }
  }

  /** {@link Denied}: each marker from `after`, whose flips its device has not read, as it forgets
   * one only once it read it (fields/log.yaml, Flipped), each record denied with its flip's code. */
  async *#marked(after: number): AsyncGenerator<Read> {
    for await (const doc of this.ctx.db
      .query("chunkMarkers")
      .withIndex("by_creation_time", (q) => q.gte("_creationTime", after)))
      yield {
        field: doc.field,
        created: doc._creationTime,
        unfolded: { row: doc._id, writer: doc.writer, records: doc.flipped },
      };
  }

  /** The cursor of `field`'s folds, and the code of a wedge holding it; `null` where no control
   * holds it. */
  async #cursor(field: string): Promise<Cursor | null> {
    const { db } = this.ctx;
    const controls = new Controls(db);
    const owner = await controls.field(field);
    if (owner === null) return null;
    const failure = Controls.failure(await controls.row(owner.table, owner.rowId));
    const root = await db
      .query("fieldRoots")
      .withIndex("by_field", (q) => q.eq("field", field))
      .first();
    const past = {
      ...(root === null ? ORIGIN : Log.past(root.upTo)),
      table: owner.table,
      rowId: owner.rowId,
    };
    return failure === undefined ? past : { ...past, wedged: failure.code };
  }

  /** {@link Denied}: `unfolded`'s records, a document a code, once however often a slice reads
   * its row again. */
  async #deny(
    field: string,
    { row, writer, records }: Exclude<Unfolded, { readonly waits: Waited }>,
  ): Promise<void> {
    const { db } = this.ctx;
    if (records.length === 0) return;
    if (
      (await db
        .query("denials")
        .withIndex("by_row", (q) => q.eq("row", row))
        .first()) !== null
    )
      return;
    const coded = new Map<string, number[]>();
    for (const { counter, code } of records) {
      const counters = coded.get(code);
      if (counters === undefined) coded.set(code, [counter]);
      else counters.push(counter);
    }
    for (const [code, counters] of coded)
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
  ): Promise<{ folds: boolean; waits?: Parked }> {
    const reset = await Reset.waiting(db);
    return reset.waits?.field === field ? reset : { folds: reset.folds };
  }

  /** {@link Folded}: whether a settle or a collecting pass runs, and the slice waiting, on any
   * field. */
  static async waiting(
    this: void,
    db: QueryCtx["db"],
  ): Promise<{ folds: boolean; waits?: Parked }> {
    const row = await Stamp.row(db);
    if (row?.status.kind !== "reset") return { folds: true };
    const progress = await Stamp.progress(db, row._id);
    const status = progress?.status;
    if (status?.kind === "clear" || status?.kind === "remint") return { folds: false };
    return status?.kind === "parked" ? { folds: true, waits: status } : { folds: true };
  }

  /** {@link Folded}: the slice after `waits`, which reads again the row it stopped at. */
  static async wake(this: void, ctx: MutationCtx, waits: Parked | undefined): Promise<void> {
    if (waits !== undefined) await Stamp.start(ctx, Stamp.resume(waits));
  }
}
