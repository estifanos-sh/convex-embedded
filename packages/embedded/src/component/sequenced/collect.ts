import type {
  GenericDatabaseWriter,
  GenericDocument,
  IndexRange,
  IndexRangeBuilder,
} from "convex/server";
import { type Infer, type Value, v } from "convex/values";

import { EmbeddedInvariantError } from "../../lib/error";

import { LIMITS } from "../../lib/limits";
import { DocumentSize } from "../../lib/size";
import { Meter } from "../meter";
import type { Pass, Work } from "../pass";
import { Controls } from "./controls";
import { Resumed } from "./resumed";
import type { Id, MutationCtx } from "../server";
import type { Collected } from "../../../../../docs/spec/fields/log.yaml";

const STEP_DOCUMENTS = 2048;
const STEP_BYTES = 2_097_152;

type Created =
  | "fieldLive"
  | "fieldRendered"
  | "fieldSeeds"
  | "fieldNodes"
  | "fieldRoots"
  | "fieldClocks"
  | "fieldControl"
  | "chunkHeads"
  | "chunkHosted";
type Indexed =
  | "fieldLog"
  | "fieldLists"
  | "fieldSeeded"
  | "fieldKeys"
  | "fieldReached"
  | "fieldIds"
  | "fieldMoves"
  | "fieldPages"
  | "chunkFolds"
  | "chunkBodies"
  | "chunkMaps"
  | "chunkNames";
type Range =
  | { kind: "created"; table: Created }
  | { kind: "indexed"; table: Indexed; index: string; columns: readonly string[] };
type Keyed = AsyncGenerator<{
  id: Id<Created | Indexed>;
  doc: GenericDocument;
  key: { [name: string]: Value };
}>;
type Fields = [
  string,
  string,
  string,
  string,
  string,
  string,
  string,
  string,
  string,
  string,
  string,
  string,
  string,
  string,
  string,
  string,
];
type Columns = GenericDocument | { _id: string };
type Ladder = {
  [table: string]: {
    document: Columns;
    fieldPaths: string;
    indexes: { [index: string]: Fields };
    searchIndexes: {};
    vectorIndexes: {};
  };
};
type Rung = IndexRangeBuilder<Columns, Fields, number>;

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

  constructor(ctx: MutationCtx) {
    this.db = ctx.db;
    this.#meter = new Meter(ctx);
  }

  /** {@link Collected} */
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
    if ((await new Controls(this.db).row(table, rowId)) !== null) return true;
    for (const field of fields)
      if (
        (await this.db
          .query("fieldControl")
          .withIndex("by_field", (q) => q.eq("field", field))
          .first()) !== null ||
        (await this.db
          .query("fieldClocks")
          .withIndex("by_field", (q) => q.eq("field", field))
          .first()) !== null ||
        (await this.db
          .query("chunkHeads")
          .withIndex("by_field", (q) => q.eq("field", field))
          .first()) !== null
      )
        return true;
    return false;
  }

  /** {@link Collected} */
  async step(work: Work): Promise<Work | null> {
    let documents = 0;
    let bytes = 0;
    const spent = (): boolean => documents >= STEP_DOCUMENTS || bytes >= STEP_BYTES;
    const from = work.resume;
    for (let row = from?.row ?? 0; row < work.rows.length; row += 1) {
      const dropped = work.rows[row];
      if (dropped === undefined) continue;
      const { table, rowId, fields } = dropped;
      const resumed = from?.row === row ? from : undefined;
      if (resumed === undefined && (await this.#meter.spent()))
        return { ...work, resume: { row, field: 0, range: 0 } };
      if (resumed === undefined && !(await this.#held(dropped))) continue;
      for (let at = resumed?.field ?? 0; at < fields.length; at += 1) {
        const field = fields[at];
        if (field === undefined) continue;
        const first = at === resumed?.field ? resumed.range : 0;
        for (let range = first; range < Collect.#RANGES.length; range += 1) {
          const after =
            at === resumed?.field && range === resumed.range
              ? Resumed.decode(resumed.after)
              : undefined;
          if (after === undefined && (await this.#meter.spent()))
            return { ...work, resume: { row, field: at, range } };
          const ranged = Collect.#RANGES[range];
          if (ranged === undefined) continue;
          for (const docs of this.#range(ranged, field, after))
            for await (const { id, doc, key } of docs) {
              await this.db.delete(id);
              documents += 1;
              bytes += DocumentSize.value(doc);
              if (spent()) return { ...work, resume: { row, field: at, range, after: key } };
            }
        }
      }
      const control = await new Controls(this.db).row(table, rowId);
      if (control !== null) await this.db.delete(control._id);
    }
    return null;
  }

  /** {@link Collected} */
  static readonly #RANGES: readonly Range[] = [
    { kind: "created", table: "fieldLive" },
    { kind: "created", table: "fieldRendered" },
    { kind: "indexed", table: "fieldLog", index: "by_cursor", columns: ["ts", "seq"] },
    { kind: "indexed", table: "fieldLists", index: "by_cursor", columns: ["slot", "ts", "seq"] },
    { kind: "indexed", table: "fieldSeeded", index: "by_slot", columns: ["slot", "ts", "seq"] },
    { kind: "created", table: "fieldSeeds" },
    {
      kind: "indexed",
      table: "fieldKeys",
      index: "by_key",
      columns: ["slot", "key", "stamp", "writer", "counter", "index"],
    },
    { kind: "indexed", table: "fieldReached", index: "by_slot", columns: ["slot", "writer"] },
    { kind: "indexed", table: "fieldIds", index: "by_lo", columns: ["writer", "lo"] },
    { kind: "indexed", table: "fieldMoves", index: "by_k", columns: ["k"] },
    { kind: "indexed", table: "fieldPages", index: "by_key", columns: ["slot", "k"] },
    { kind: "created", table: "fieldNodes" },
    { kind: "created", table: "fieldRoots" },
    { kind: "created", table: "fieldClocks" },
    { kind: "created", table: "fieldControl" },
    { kind: "created", table: "chunkHeads" },
    { kind: "indexed", table: "chunkFolds", index: "by_counter", columns: ["counter"] },
    { kind: "indexed", table: "chunkBodies", index: "by_inc", columns: ["address", "inc", "part"] },
    { kind: "indexed", table: "chunkMaps", index: "by_version", columns: ["version"] },
    { kind: "indexed", table: "chunkNames", index: "by_index", columns: ["index"] },
    { kind: "created", table: "chunkHosted" },
  ];

  /** {@link Collected} */
  #range(range: Range, field: string, after: Resumed | undefined): Keyed[] {
    return range.kind === "created"
      ? [this.#created(range.table, field, after)]
      : this.#indexed(range, field, after);
  }

  /** {@link Collected} */
  async *#created(table: Created, field: string, after: Resumed | undefined): Keyed {
    const docs = this.db.query(table).withIndex("by_field", (q) => {
      const own = q.eq("field", field);
      return after === undefined ? own : own.gte("_creationTime", after.number("time"));
    });
    for await (const doc of docs) yield { id: doc._id, doc, key: { time: doc._creationTime } };
  }

  /** {@link Collected} */
  #indexed(
    { table, index, columns }: Extract<Range, { kind: "indexed" }>,
    field: string,
    after: Resumed | undefined,
  ): Keyed[] {
    const db: GenericDatabaseWriter<Ladder> = this.db;
    if (after === undefined)
      return [
        this.#keyed(
          table,
          columns,
          db.query(table).withIndex(index, (q) => q.eq("field", field)),
        ),
      ];
    const last = columns.length - 1;
    return columns
      .map((column, depth) =>
        this.#keyed(
          table,
          columns,
          db.query(table).withIndex(index, (q): IndexRange => {
            let rung: Rung = q.eq("field", field);
            for (const fixed of columns.slice(0, depth)) rung = rung.eq(fixed, after.value(fixed));
            return depth === last
              ? rung.gte(column, after.value(column))
              : rung.gt(column, after.value(column));
          }),
        ),
      )
      .reverse();
  }

  async *#keyed(
    table: Indexed,
    columns: readonly string[],
    docs: AsyncIterable<GenericDocument>,
  ): Keyed {
    for await (const doc of docs) {
      const id = typeof doc._id === "string" ? this.db.normalizeId(table, doc._id) : null;
      if (id === null) throw new EmbeddedInvariantError(`collect: no ${table} id`);
      const key: { [name: string]: Value } = {};
      for (const column of columns) {
        const value = doc[column];
        if (value !== undefined) key[column] = value;
      }
      yield { id, doc, key };
    }
  }
}
