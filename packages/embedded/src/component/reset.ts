import { Rows } from "../lib/rows";
import type { EmbeddedErrorCode } from "../lib/error";
import { Records } from "./chunked/records";
import { Keyrings } from "./keyring";
import { Meter } from "./meter";
import { Controls } from "./sequenced/controls";
import { ORIGIN, type Past, logPast } from "./sequenced/log";
import { View } from "./sequenced/view";
import type { Receipt } from "./sequenced/answers";
import { Writer } from "../sequence/writer";
import type { Doc, Id, MutationCtx, QueryCtx } from "./server";
import { CLEARED, Contract } from "./contract";
import { SCRUBBED, Stamp, type Waited } from "./stamp";
import type { Parked } from "./stamped";
import type {
  Cleared,
  Cost,
  Denied,
  Folded,
  Ids,
  Kept,
  Slices,
} from "../../../../docs/spec/sync/reset.md";
import type { Flipped } from "../../../../docs/spec/fields/log.yaml";

/** {@link Folded} */
const LOGS = ["chunkRows", "fieldLog", "chunkMarkers"] as const;

/** {@link Denied} */
const WEDGED: EmbeddedErrorCode = "EMBEDDED_INVARIANT";
/** {@link Flipped} */
const FLIPPED: EmbeddedErrorCode = "EMBEDDED_REJECTED";

/** {@link Denied} */
interface Denial {
  readonly counter: number;
  readonly code: string;
}

/** {@link Denied} */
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

  /** {@link Cost}, {@link Folded}, {@link Kept}, {@link Ids}, {@link Cleared} */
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
      const from =
        resume?.table === "keyrings"
          ? LOGS.length
          : Math.max(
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
      const keyrings = new Keyrings(ctx);
      const after = resume?.table === "keyrings" ? resume.after : 0;
      for await (const head of ctx.db
        .query("keyrings")
        .withIndex("by_creation_time", (q) => q.gte("_creationTime", after))) {
        await keyrings.refile(ctx, head);
        if ((await meter.shortfall(line)) !== undefined) {
          await Stamp.start(ctx, {
            kind: "read",
            table: "keyrings",
            after: head._creationTime,
            ...kept(),
          });
          return;
        }
      }
    }
    const cleared = resume?.kind === "clear" ? resume : undefined;
    // {@link Slices}
    const walked = [...CLEARED, ...SCRUBBED];
    const from = Math.max(
      0,
      walked.findIndex((table) => table === cleared?.table),
    );
    for (const table of walked.slice(from)) {
      const after = table === cleared?.table ? cleared.after : 0;
      for await (const doc of ctx.db
        .query(table)
        .withIndex("by_creation_time", (q) => q.gte("_creationTime", after))) {
        if ("writers" in doc) index = Math.max(index, doc.writers);
        if ("clocks" in doc) await Reset.#clock(ctx, doc.field, doc.clocks);
        if (table === "admissions" || table === "receipts") await Reset.#scrub(ctx, doc);
        else await ctx.db.delete(doc._id);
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

  /** {@link Kept} */
  static async #scrub(
    this: void,
    ctx: MutationCtx,
    doc: Doc<(typeof CLEARED)[number] | (typeof SCRUBBED)[number]>,
  ): Promise<void> {
    if ("collection" in doc) {
      const slot = doc.slot?.map(Reset.#scrubbed);
      const scrubbed = slot?.some((entry, at) => entry !== doc.slot?.[at]) === true;
      if (doc.logged !== undefined || doc.deployed !== undefined || scrubbed)
        await ctx.db.patch("admissions", doc._id, {
          logged: undefined,
          deployed: undefined,
          ...(scrubbed ? { slot } : {}),
        });
      return;
    }
    if (!("through" in doc && "entries" in doc)) return;
    const entries = doc.entries.map(Reset.#scrubbed);
    if (entries.every((entry, at) => entry === doc.entries[at])) return;
    await ctx.db.patch("receipts", doc._id, { entries });
  }

  /** {@link Kept} */
  static #scrubbed(this: void, receipt: Receipt): Receipt {
    if (!("held" in receipt || "bare" in receipt || "keyed" in receipt)) return receipt;
    const { held: _held, bare: _bare, keyed: _keyed, ...rest } = receipt;
    return rest;
  }

  /** {@link Ids} */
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

  /** {@link Folded}, {@link Denied} */
  async *#chunked(after: number): AsyncGenerator<Read> {
    const controls = new Map<string, Doc<"chunkHeads"> | null>();
    const failures = new Rows<string | undefined>();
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
      const { table, rowId } = control;
      if (!failures.has(table, rowId))
        failures.set(
          table,
          rowId,
          Controls.failure(await new Controls(this.ctx.db).row(table, rowId))?.code,
        );
      const wedged = failures.get(table, rowId);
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

  /** {@link Folded}, {@link Denied}; docs/spec/fields/log.yaml, Collected */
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
      const at = logPast(doc);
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

  /** {@link Denied} */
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

  /** {@link Denied} */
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
      ...(root === null ? ORIGIN : logPast(root.upTo)),
      table: owner.table,
      rowId: owner.rowId,
    };
    return failure === undefined ? past : { ...past, wedged: failure.code };
  }

  /** {@link Denied}; docs/spec/fields/log.yaml, Flipped */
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

  /** {@link Denied} */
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

  /** {@link Folded} */
  static async settles(
    this: void,
    db: QueryCtx["db"],
    field: string,
  ): Promise<{ folds: boolean; waits?: Parked }> {
    const reset = await Reset.waiting(db);
    return reset.waits?.field === field ? reset : { folds: reset.folds };
  }

  /** {@link Folded} */
  static async waiting(
    this: void,
    db: QueryCtx["db"],
  ): Promise<{ folds: boolean; waits?: Parked }> {
    const { row } = await Contract.open(db);
    if (row?.status.kind !== "reset") return { folds: true };
    const progress = await Stamp.progress(db, row._id);
    const status = progress?.status;
    if (status?.kind === "clear" || status?.kind === "remint") return { folds: false };
    return status?.kind === "parked" ? { folds: true, waits: status } : { folds: true };
  }

  /** {@link Folded} */
  static async wake(this: void, ctx: MutationCtx, waits: Parked | undefined): Promise<void> {
    if (waits !== undefined) await Stamp.start(ctx, Stamp.resume(waits));
  }
}
