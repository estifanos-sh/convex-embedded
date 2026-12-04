import { type Infer, type Value, v } from "convex/values";

import { LIMITS } from "../../lib/limits";
import { DocumentSize } from "../../lib/size";
import { Meter } from "../meter";
import type { Pass, Work } from "../pass";
import { Controls } from "./controls";
import { Resumed } from "./resumed";
import type { Doc, MutationCtx } from "../server";
import type { Collected, Fence } from "../../../../../docs/spec/fields/log.yaml";

const STEP_DOCUMENTS = 2048;
const STEP_BYTES = 2_097_152;

type Held = Doc<
  | "fieldLive"
  | "fieldLog"
  | "fieldPages"
  | "fieldNodes"
  | "fieldIds"
  | "fieldMoves"
  | "fieldKeys"
  | "fieldLists"
  | "fieldSeeds"
  | "fieldSeeded"
  | "fieldReached"
  | "fieldRendered"
  | "fieldRoots"
  | "fieldClocks"
  | "fieldControl"
>;
type Keyed = AsyncGenerator<{ doc: Held; key: { [name: string]: Value } }>;

export const droppedValidator = () =>
  v.object({
    table: v.string(),
    rowId: v.string(),
    fields: v.array(v.string()),
  });

export type Dropped = Infer<ReturnType<typeof droppedValidator>>;

/** {@link Collected} */
export class Collect {
  readonly #meter: Meter;
  private readonly db: MutationCtx["db"];
  readonly #snapshot: bigint;

  constructor(ctx: MutationCtx) {
    this.db = ctx.db;
    this.#meter = new Meter(ctx);
    this.#snapshot = ctx.meta.getSnapshotTs();
  }

  /**
   * {@link Fence}: the passes that delete the fences each of `rows`, which this call of the log
   * just fenced, supersedes: `arrayItems` rows a pass, each with the call's snapshot.
   */
  async fenced(pass: Pass, rows: readonly { table: string; rowId: string }[]): Promise<void> {
    for (let at = 0; at < rows.length; at += LIMITS.arrayItems)
      await pass.start({
        pass: "fence",
        snapshot: this.#snapshot,
        rows: rows.slice(at, at + LIMITS.arrayItems).map(({ table, rowId }) => ({ table, rowId })),
      });
  }

  /**
   * The passes for every row a run dropped: as many as a pass document holds, each an insert and a
   * schedule, whatever the rows.
   */
  async start(pass: Pass, rows: readonly Dropped[]): Promise<void> {
    const room = LIMITS.documentBytes - LIMITS.componentRowBytes;
    let chunk: Dropped[] = [];
    let bytes = 0;
    for (const { table, rowId, fields } of rows) {
      const row = { table, rowId, fields: [...fields] };
      const size = DocumentSize.value(row);
      if (chunk.length > 0 && (bytes + size > room || chunk.length >= LIMITS.arrayItems)) {
        await pass.start({ pass: "collect", rows: chunk });
        chunk = [];
        bytes = 0;
      }
      chunk.push(row);
      bytes += size;
    }
    if (chunk.length > 0) await pass.start({ pass: "collect", rows: chunk });
  }

  async #held({ table, rowId, fields }: Dropped): Promise<boolean> {
    const fence = await this.#fence(table, rowId).first();
    if (fence !== null || (await new Controls(this.db).row(table, rowId)) !== null) return true;
    for (const field of fields)
      if (
        (await this.db
          .query("fieldControl")
          .withIndex("by_field", (q) => q.eq("field", field))
          .first()) !== null ||
        (await this.db
          .query("fieldClocks")
          .withIndex("by_field", (q) => q.eq("field", field))
          .first()) !== null
      )
        return true;
    return false;
  }

  #fence(table: string, rowId: string) {
    return this.db
      .query("fieldFences")
      .withIndex("by_row", (q) => q.eq("table", table).eq("rowId", rowId));
  }

  /**
   * One bounded slice of the pass: from where `work` resumes, each row that holds documents still
   * has its fields' deleted, and the step answers the work that is left, resuming after the last
   * document it deleted or at the range its transaction had no room left for, or `null` once every
   * row is cleared.
   */
  async step(work: Work): Promise<Work | null> {
    if (work.pass === "fence") return await this.#superseded(work);
    let documents = 0;
    let bytes = 0;
    const spent = (): boolean => documents >= STEP_DOCUMENTS || bytes >= STEP_BYTES;
    const from = work.resume;
    for (let row = from?.row ?? 0; row < work.rows.length; row += 1) {
      const dropped = work.rows[row];
      if (dropped === undefined) continue;
      const { table, rowId, fields } = dropped;
      const resumed = from?.row === row ? from : undefined;
      if (resumed === undefined) {
        if (await this.#meter.spent()) return { ...work, resume: { row, field: 0, range: 0 } };
        if (!(await this.#held(dropped))) continue;
      }
      for (let at = resumed?.field ?? 0; at < fields.length; at += 1) {
        const field = fields[at];
        if (field === undefined) continue;
        const first = at === resumed?.field ? resumed.range : 0;
        for (let range = first; range < Collect.#RANGES; range += 1) {
          const after =
            at === resumed?.field && range === resumed.range
              ? Resumed.decode(resumed.after)
              : undefined;
          if (after === undefined && (await this.#meter.spent()))
            return { ...work, resume: { row, field: at, range } };
          for (const docs of this.#range(range, field, after))
            for await (const { doc, key } of docs) {
              await this.db.delete(doc._id);
              documents += 1;
              bytes += DocumentSize.value(doc);
              if (spent()) return { ...work, resume: { row, field: at, range, after: key } };
            }
        }
      }
      for await (const doc of this.#fence(table, rowId)) {
        await this.db.delete(doc._id);
        documents += 1;
        if (spent()) return { ...work, resume: { row, field: fields.length, range: 0 } };
      }
      const control = await new Controls(this.db).row(table, rowId);
      if (control !== null) await this.db.delete(control._id);
    }
    return null;
  }

  /**
   * {@link Fence}: one bounded slice of a fence pass: of each row from where `work` resumes, the
   * fences of the newest commit at or before the snapshot of the call that fenced it, which that
   * call's fence superseded, and the work that is left, resuming at the commit it was deleting, or
   * `null` once every row is done.
   */
  async #superseded(work: Extract<Work, { pass: "fence" }>): Promise<Work | null> {
    let documents = 0;
    for (let row = work.resume?.row ?? 0; row < work.rows.length; row += 1) {
      const fenced = work.rows[row];
      if (fenced === undefined) continue;
      const { table, rowId } = fenced;
      const resumed = work.resume?.row === row ? work.resume.at : undefined;
      if (await this.#meter.spent())
        return { ...work, resume: resumed === undefined ? { row } : { row, at: resumed } };
      const at =
        resumed ??
        (
          await this.db
            .query("fieldFences")
            .withIndex("by_row", (q) =>
              q.eq("table", table).eq("rowId", rowId).lte("at", work.snapshot),
            )
            .order("desc")
            .first()
        )?.at;
      if (typeof at !== "bigint") continue;
      for await (const doc of this.db
        .query("fieldFences")
        .withIndex("by_row", (q) => q.eq("table", table).eq("rowId", rowId).eq("at", at))) {
        await this.db.delete(doc._id);
        documents += 1;
        if (documents >= STEP_DOCUMENTS) return { ...work, resume: { row, at } };
      }
    }
    return null;
  }

  static readonly #RANGES = 15;

  /**
   * The queries that read a field's documents of one table in index order from `after`, the last
   * document a step deleted (none from the start): the rest of its last key's prefix, then each
   * prefix past it, so a read never walks the tombstones of what earlier steps deleted.
   */
  #range(range: number, field: string, after: Resumed | undefined): Keyed[] {
    const { db } = this;
    switch (range) {
      case 0:
        return [
          Collect.#keyed(
            db.query("fieldLive").withIndex("by_field", (q) => {
              const own = q.eq("field", field);
              return after === undefined ? own : own.gte("_creationTime", after.number("time"));
            }),
            ({ _creationTime }) => ({ time: _creationTime }),
          ),
        ];
      case 1:
        return [
          Collect.#keyed(
            db.query("fieldRendered").withIndex("by_field", (q) => {
              const own = q.eq("field", field);
              return after === undefined ? own : own.gte("_creationTime", after.number("time"));
            }),
            ({ _creationTime }) => ({ time: _creationTime }),
          ),
        ];
      case 2:
        return after === undefined
          ? [
              Collect.#keyed(
                db.query("fieldLog").withIndex("by_cursor", (q) => q.eq("field", field)),
                ({ ts, seq }) => ({ ts, seq }),
              ),
            ]
          : [
              Collect.#keyed(
                db
                  .query("fieldLog")
                  .withIndex("by_cursor", (q) =>
                    q
                      .eq("field", field)
                      .eq("ts", after.bigint("ts"))
                      .gte("seq", after.number("seq")),
                  ),
                ({ ts, seq }) => ({ ts, seq }),
              ),
              Collect.#keyed(
                db
                  .query("fieldLog")
                  .withIndex("by_cursor", (q) => q.eq("field", field).gt("ts", after.bigint("ts"))),
                ({ ts, seq }) => ({ ts, seq }),
              ),
            ];
      case 3:
        return after === undefined
          ? [
              Collect.#keyed(
                db.query("fieldLists").withIndex("by_cursor", (q) => q.eq("field", field)),
                ({ slot, ts, seq }) => ({ slot, ts, seq }),
              ),
            ]
          : [
              Collect.#keyed(
                db
                  .query("fieldLists")
                  .withIndex("by_cursor", (q) =>
                    q
                      .eq("field", field)
                      .eq("slot", after.string("slot"))
                      .eq("ts", after.bigint("ts"))
                      .gte("seq", after.number("seq")),
                  ),
                ({ slot, ts, seq }) => ({ slot, ts, seq }),
              ),
              Collect.#keyed(
                db
                  .query("fieldLists")
                  .withIndex("by_cursor", (q) =>
                    q
                      .eq("field", field)
                      .eq("slot", after.string("slot"))
                      .gt("ts", after.bigint("ts")),
                  ),
                ({ slot, ts, seq }) => ({ slot, ts, seq }),
              ),
              Collect.#keyed(
                db
                  .query("fieldLists")
                  .withIndex("by_cursor", (q) =>
                    q.eq("field", field).gt("slot", after.string("slot")),
                  ),
                ({ slot, ts, seq }) => ({ slot, ts, seq }),
              ),
            ];
      case 4:
        return after === undefined
          ? [
              Collect.#keyed(
                db.query("fieldSeeded").withIndex("by_slot", (q) => q.eq("field", field)),
                ({ slot, ts, seq }) => ({ slot, ts, seq }),
              ),
            ]
          : [
              Collect.#keyed(
                db
                  .query("fieldSeeded")
                  .withIndex("by_slot", (q) =>
                    q
                      .eq("field", field)
                      .eq("slot", after.string("slot"))
                      .eq("ts", after.bigint("ts"))
                      .gte("seq", after.number("seq")),
                  ),
                ({ slot, ts, seq }) => ({ slot, ts, seq }),
              ),
              Collect.#keyed(
                db
                  .query("fieldSeeded")
                  .withIndex("by_slot", (q) =>
                    q
                      .eq("field", field)
                      .eq("slot", after.string("slot"))
                      .gt("ts", after.bigint("ts")),
                  ),
                ({ slot, ts, seq }) => ({ slot, ts, seq }),
              ),
              Collect.#keyed(
                db
                  .query("fieldSeeded")
                  .withIndex("by_slot", (q) =>
                    q.eq("field", field).gt("slot", after.string("slot")),
                  ),
                ({ slot, ts, seq }) => ({ slot, ts, seq }),
              ),
            ];
      case 5:
        return [
          Collect.#keyed(
            db.query("fieldSeeds").withIndex("by_field", (q) => {
              const own = q.eq("field", field);
              return after === undefined ? own : own.gte("_creationTime", after.number("time"));
            }),
            ({ _creationTime }) => ({ time: _creationTime }),
          ),
        ];
      case 6:
        return after === undefined
          ? [
              Collect.#keyed(
                db.query("fieldKeys").withIndex("by_key", (q) => q.eq("field", field)),
                Collect.#key,
              ),
            ]
          : [
              Collect.#keyed(
                db
                  .query("fieldKeys")
                  .withIndex("by_key", (q) =>
                    q
                      .eq("field", field)
                      .eq("slot", after.string("slot"))
                      .eq("key", after.string("key"))
                      .eq("stamp", after.number("stamp"))
                      .eq("writer", after.string("writer"))
                      .eq("counter", after.number("counter"))
                      .gte("index", after.number("index")),
                  ),
                Collect.#key,
              ),
              Collect.#keyed(
                db
                  .query("fieldKeys")
                  .withIndex("by_key", (q) =>
                    q
                      .eq("field", field)
                      .eq("slot", after.string("slot"))
                      .eq("key", after.string("key"))
                      .eq("stamp", after.number("stamp"))
                      .eq("writer", after.string("writer"))
                      .gt("counter", after.number("counter")),
                  ),
                Collect.#key,
              ),
              Collect.#keyed(
                db
                  .query("fieldKeys")
                  .withIndex("by_key", (q) =>
                    q
                      .eq("field", field)
                      .eq("slot", after.string("slot"))
                      .eq("key", after.string("key"))
                      .eq("stamp", after.number("stamp"))
                      .gt("writer", after.string("writer")),
                  ),
                Collect.#key,
              ),
              Collect.#keyed(
                db
                  .query("fieldKeys")
                  .withIndex("by_key", (q) =>
                    q
                      .eq("field", field)
                      .eq("slot", after.string("slot"))
                      .eq("key", after.string("key"))
                      .gt("stamp", after.number("stamp")),
                  ),
                Collect.#key,
              ),
              Collect.#keyed(
                db
                  .query("fieldKeys")
                  .withIndex("by_key", (q) =>
                    q
                      .eq("field", field)
                      .eq("slot", after.string("slot"))
                      .gt("key", after.string("key")),
                  ),
                Collect.#key,
              ),
              Collect.#keyed(
                db
                  .query("fieldKeys")
                  .withIndex("by_key", (q) =>
                    q.eq("field", field).gt("slot", after.string("slot")),
                  ),
                Collect.#key,
              ),
            ];
      case 7:
        return after === undefined
          ? [
              Collect.#keyed(
                db.query("fieldReached").withIndex("by_slot", (q) => q.eq("field", field)),
                ({ slot, writer }) => ({ slot, writer }),
              ),
            ]
          : [
              Collect.#keyed(
                db
                  .query("fieldReached")
                  .withIndex("by_slot", (q) =>
                    q
                      .eq("field", field)
                      .eq("slot", after.string("slot"))
                      .gte("writer", after.string("writer")),
                  ),
                ({ slot, writer }) => ({ slot, writer }),
              ),
              Collect.#keyed(
                db
                  .query("fieldReached")
                  .withIndex("by_slot", (q) =>
                    q.eq("field", field).gt("slot", after.string("slot")),
                  ),
                ({ slot, writer }) => ({ slot, writer }),
              ),
            ];
      case 8:
        return after === undefined
          ? [
              Collect.#keyed(
                db.query("fieldIds").withIndex("by_lo", (q) => q.eq("field", field)),
                ({ writer, lo }) => ({ writer, lo }),
              ),
            ]
          : [
              Collect.#keyed(
                db
                  .query("fieldIds")
                  .withIndex("by_lo", (q) =>
                    q
                      .eq("field", field)
                      .eq("writer", after.string("writer"))
                      .gte("lo", after.number("lo")),
                  ),
                ({ writer, lo }) => ({ writer, lo }),
              ),
              Collect.#keyed(
                db
                  .query("fieldIds")
                  .withIndex("by_lo", (q) =>
                    q.eq("field", field).gt("writer", after.string("writer")),
                  ),
                ({ writer, lo }) => ({ writer, lo }),
              ),
            ];
      case 9:
        return [
          Collect.#keyed(
            db.query("fieldMoves").withIndex("by_k", (q) => {
              const own = q.eq("field", field);
              return after === undefined ? own : own.gte("k", after.string("k"));
            }),
            ({ k }) => ({ k }),
          ),
        ];
      case 10:
        return after === undefined
          ? [
              Collect.#keyed(
                db.query("fieldPages").withIndex("by_key", (q) => q.eq("field", field)),
                ({ slot, k }) => ({ slot, k }),
              ),
            ]
          : [
              Collect.#keyed(
                db
                  .query("fieldPages")
                  .withIndex("by_key", (q) =>
                    q
                      .eq("field", field)
                      .eq("slot", after.string("slot"))
                      .gte("k", after.string("k")),
                  ),
                ({ slot, k }) => ({ slot, k }),
              ),
              Collect.#keyed(
                db
                  .query("fieldPages")
                  .withIndex("by_key", (q) =>
                    q.eq("field", field).gt("slot", after.string("slot")),
                  ),
                ({ slot, k }) => ({ slot, k }),
              ),
            ];
      case 11:
        return [
          Collect.#keyed(
            db.query("fieldNodes").withIndex("by_field", (q) => {
              const own = q.eq("field", field);
              return after === undefined ? own : own.gte("_creationTime", after.number("time"));
            }),
            ({ _creationTime }) => ({ time: _creationTime }),
          ),
        ];
      case 12:
        return [
          Collect.#keyed(
            db.query("fieldRoots").withIndex("by_field", (q) => {
              const own = q.eq("field", field);
              return after === undefined ? own : own.gte("_creationTime", after.number("time"));
            }),
            ({ _creationTime }) => ({ time: _creationTime }),
          ),
        ];
      case 13:
        return [
          Collect.#keyed(
            db.query("fieldClocks").withIndex("by_field", (q) => {
              const own = q.eq("field", field);
              return after === undefined ? own : own.gte("_creationTime", after.number("time"));
            }),
            ({ _creationTime }) => ({ time: _creationTime }),
          ),
        ];
      default:
        return [
          Collect.#keyed(
            db.query("fieldControl").withIndex("by_field", (q) => {
              const own = q.eq("field", field);
              return after === undefined ? own : own.gte("_creationTime", after.number("time"));
            }),
            ({ _creationTime }) => ({ time: _creationTime }),
          ),
        ];
    }
  }

  static #key(this: void, { slot, key, stamp, writer, counter, index }: Doc<"fieldKeys">) {
    return { slot, key, stamp, writer, counter, index };
  }

  static async *#keyed<D extends Held>(
    docs: AsyncIterable<D>,
    key: (doc: D) => { [name: string]: Value },
  ): AsyncGenerator<{ doc: D; key: { [name: string]: Value } }> {
    for await (const doc of docs) yield { doc, key: key(doc) };
  }
}
