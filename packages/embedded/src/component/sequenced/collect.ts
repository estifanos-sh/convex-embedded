import { type Infer, type Value, v } from "convex/values";

import { DocumentSize } from "../../lib/size";
import type { Pass, Work } from "../pass";
import { Resumed } from "./resumed";
import type { Doc, MutationCtx } from "../server";
import type { Collected } from "../../../../../docs/spec/fields/log.yaml";

const STEP_DOCUMENTS = 2048;
const STEP_BYTES = 2_097_152;

type Held = Doc<
  | "fieldLive"
  | "fieldLog"
  | "fieldShown"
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
  | "fieldControl"
>;
type Keyed = AsyncGenerator<{ doc: Held; key: { [name: string]: Value } }>;

export const droppedValidator = v.object({
  table: v.string(),
  rowId: v.string(),
  fields: v.array(v.string()),
});

export type Dropped = Infer<typeof droppedValidator>;

/** {@link Collected} */
export class Collect {
  constructor(private readonly db: MutationCtx["db"]) {}

  async start(pass: Pass, { table, rowId, fields }: Dropped): Promise<void> {
    if (!(await this.#held({ table, rowId, fields }))) return;
    await pass.start({ pass: "collect", table, rowId, fields: [...fields] });
  }

  async #held({ table, rowId, fields }: Dropped): Promise<boolean> {
    const fence = await this.#fence(table, rowId).first();
    if (fence !== null) return true;
    for (const field of fields)
      if (
        (await this.db
          .query("fieldControl")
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
   * One bounded slice of the pass: deletes from where `work` resumes, and answers the work that
   * is left, resuming after the last document it deleted, or `null` once every field is cleared.
   */
  async step(work: Work): Promise<Work | null> {
    const { table, rowId, fields } = work;
    let documents = 0;
    let bytes = 0;
    const spent = (): boolean => documents >= STEP_DOCUMENTS || bytes >= STEP_BYTES;
    const from = work.resume ?? { field: 0, range: 0 };
    for (let at = from.field; at < fields.length; at += 1) {
      const field = fields[at];
      if (field === undefined) continue;
      for (let range = at === from.field ? from.range : 0; range < Collect.#RANGES; range += 1) {
        const resumed =
          at === from.field && range === from.range ? Resumed.decode(from.after) : undefined;
        for (const docs of this.#range(range, field, resumed))
          for await (const { doc, key } of docs) {
            await this.db.delete(doc._id);
            documents += 1;
            bytes += DocumentSize.value(doc);
            if (spent()) return { ...work, resume: { field: at, range, after: key } };
          }
      }
    }
    for await (const doc of this.#fence(table, rowId)) {
      await this.db.delete(doc._id);
      documents += 1;
      if (spent()) return { ...work, resume: { field: fields.length, range: 0 } };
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
                db.query("fieldShown").withIndex("by_writer", (q) => q.eq("field", field)),
                ({ writer, counter }) => ({ writer, counter }),
              ),
            ]
          : [
              Collect.#keyed(
                db
                  .query("fieldShown")
                  .withIndex("by_writer", (q) =>
                    q
                      .eq("field", field)
                      .eq("writer", after.string("writer"))
                      .gte("counter", after.number("counter")),
                  ),
                ({ writer, counter }) => ({ writer, counter }),
              ),
              Collect.#keyed(
                db
                  .query("fieldShown")
                  .withIndex("by_writer", (q) =>
                    q.eq("field", field).gt("writer", after.string("writer")),
                  ),
                ({ writer, counter }) => ({ writer, counter }),
              ),
            ];
      case 4:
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
      case 5:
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
      case 6:
        return [
          Collect.#keyed(
            db.query("fieldSeeds").withIndex("by_field", (q) => {
              const own = q.eq("field", field);
              return after === undefined ? own : own.gte("_creationTime", after.number("time"));
            }),
            ({ _creationTime }) => ({ time: _creationTime }),
          ),
        ];
      case 7:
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
      case 8:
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
      case 9:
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
      case 10:
        return [
          Collect.#keyed(
            db.query("fieldMoves").withIndex("by_k", (q) => {
              const own = q.eq("field", field);
              return after === undefined ? own : own.gte("k", after.string("k"));
            }),
            ({ k }) => ({ k }),
          ),
        ];
      case 11:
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
      case 12:
        return [
          Collect.#keyed(
            db.query("fieldNodes").withIndex("by_field", (q) => {
              const own = q.eq("field", field);
              return after === undefined ? own : own.gte("_creationTime", after.number("time"));
            }),
            ({ _creationTime }) => ({ time: _creationTime }),
          ),
        ];
      case 13:
        return [
          Collect.#keyed(
            db.query("fieldRoots").withIndex("by_field", (q) => {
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
