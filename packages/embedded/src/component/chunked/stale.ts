import type { FunctionReturnType } from "convex/server";

import { api, internal } from "../_generated/api";
import type { Doc, MutationCtx } from "../server";
import { Meter } from "../meter";
import { Room } from "../room";
import { Receipts } from "../sequenced/receipts";
import { Log } from "./log";
import { ConvexStore, type Chunked, type Fields } from "./store";
import type { Version } from "./version";
import type { Ask, Checked, Entered, Holds, Kept, Logging, Row, Source, Stored } from "./source";
import { Unpushed } from "./unpushed";
import { hostedError } from "../../lib/error";
import { LIMITS } from "../../lib/limits";
import { Paged } from "../../server/paged";
import type { Kind } from "../../sequence/schema";
import type { Behind, Hold } from "../../../../../docs/spec/fields/log.yaml";
import type { Stale as StaleLaw } from "../../../../../docs/spec/runtime/meta.yaml";

const CHUNKED: readonly Chunked[] = [
  "chunkHeads",
  "chunkBodies",
  "chunkMaps",
  "chunkNames",
  "chunkRows",
  "chunkMarkers",
  "chunkHosted",
  "chunkFolds",
  "admissions",
];

/** {@link Behind}, {@link Hold}, {@link StaleLaw}: the push's chunked fields as `fields.push` reads
 * and writes them: every read of chunk state a query on the stale snapshot, every write its own,
 * and each row as its caller's run read it. */
export class Stale implements Source {
  constructor(
    private readonly ctx: MutationCtx,
    /** Each field's row, by field. */
    private readonly rows: ReadonlyMap<string, Row>,
    /** Each held field's kind, by table and name. */
    private readonly kinds: ReadonlyMap<string, Kind>,
  ) {}

  get now(): bigint {
    return this.ctx.meta.getSnapshotTs();
  }

  /** {@link Behind}: one snapshot's `S`, the transaction's own, read a page of fields at a time. */
  async check(asking: Ask): Promise<Checked> {
    const asked = asking.fields.map((field) => {
      const row = this.#row(field.field);
      return {
        field: field.field,
        rowId: field.rowId,
        kind: this.#kind(field.table, field.name),
        digest: row.digest,
        ops: [...field.ops],
        ...(field.unstarted === undefined ? {} : { unstarted: true }),
      };
    });
    const snaps: Checked["fields"][number]["snap"][] = [];
    let read: { writer: Checked["writer"]; stamp: string; at: bigint } | undefined;
    while (snaps.length < asked.length || read === undefined) {
      const page = asked.slice(snaps.length, snaps.length + LIMITS.indexRanges);
      const { snaps: answered, ...rest } = await this.ctx.runQuery(
        internal.chunks.view,
        { writer: asking.writer, whole: asking.whole, fields: Paged.encode(page) },
        { useStaleSnapshot: true },
      );
      if (rest.at !== this.now) throw Unpushed.encode({ kind: "unsnapshot" });
      read ??= rest;
      const next = Paged.decode(answered);
      if (next.length === 0 && page.length > 0)
        throw hostedError("EMBEDDED_INVARIANT", "a push's view answered no field");
      snaps.push(...next);
    }
    return {
      writer: read.writer,
      stamp: read.stamp,
      at: read.at,
      fields: asking.fields.map((field, at) => {
        const snap = snaps[at];
        if (snap === undefined) throw hostedError("EMBEDDED_INVARIANT", "a push's view fell short");
        const { value, digest, entry, bytes } = this.#row(field.field);
        return { value, digest, ...(entry === undefined ? {} : { entry }), bytes, snap };
      }),
    };
  }

  stored(field: string): Stored {
    const { value, digest, entry, bytes } = this.#row(field);
    return { value, digest, ...(entry === undefined ? {} : { entry }), bytes };
  }

  async bodies(
    field: string,
    incs: number[],
    version: Version,
  ): Promise<Doc<"chunkBodies">[] | null> {
    return await this.ctx.runQuery(
      api.chunks.bodies,
      { field, incs, version },
      { useStaleSnapshot: true },
    );
  }

  async kept(
    field: string,
    version: Version,
    seed: string | undefined,
  ): Promise<Uint8Array[] | undefined> {
    const parts = await this.ctx.runQuery(
      api.chunks.kept,
      { field, version, ...(seed === undefined ? {} : { seed }) },
      { useStaleSnapshot: true },
    );
    return parts?.map((part) => new Uint8Array(part));
  }

  /** {@link Hold}: each field whose row stands folded on the stale snapshot over a draft, whose
   * writes this transaction makes; a field whose row is gone keeps its log. */
  async hold(
    fields: readonly Holds[],
    keep: { bytes: number; documents: number },
  ): Promise<{ held: ReadonlySet<string>; entered: readonly Entered[] }> {
    const kept = { ...keep };
    const holding: { each: Holds; row: Row }[] = [];
    for (const each of fields) {
      const row = this.#row(each.place.field);
      if (row.gone === true) {
        kept.bytes += each.logged;
        kept.documents += 1;
      } else holding.push({ each, row });
    }
    const held = new Set<string>();
    const entered: Entered[] = [];
    if (holding.length === 0) return { held, entered };
    const drafted = await this.ctx.runQuery(
      internal.chunks.drafted,
      { fields: Paged.encode(holding.map(({ each, row }) => Stale.#asked(each, row))) },
      { useStaleSnapshot: true },
    );
    await this.#write(drafted.writes);
    for (const { writer, counter, code } of drafted.flips)
      await new Receipts(this.ctx.db, writer).flip(counter, code);
    const answers = Paged.decode(drafted.answers);
    for (const [at, { each, row }] of holding.entries()) {
      const answer = answers[at];
      if (answer?.held !== true) throw Unpushed.encode({ kind: "held" });
      held.add(each.place.field);
      const taken = drafted.taken[at] ?? [];
      if (row.room !== undefined) await new Room(this.ctx).folded(each.place, taken, row.room);
      const { folded } = answer;
      if (folded.kind !== "folded" || !folded.entered) continue;
      const { table, rowId, name } = each.place;
      entered.push({
        table,
        rowId,
        name,
        ...(folded.shown && folded.value !== undefined ? { value: folded.value } : {}),
        version: folded.version,
        present: row.present,
        kind: each.kind,
      });
    }
    await new Meter(this.ctx).hold(
      Meter.plus(drafted.reserve, { bytesWritten: kept.bytes, documentsWritten: kept.documents }),
    );
    return { held, entered };
  }

  /** {@link Hold}: the receipts' verdicts, the writer's marks and the rows no hold folded. */
  async log(logging: Logging, verdicts: readonly Kept[]): Promise<void> {
    await new Receipts(this.ctx.db, logging.writer).hold(verdicts);
    await new Log(new ConvexStore(this.ctx)).write({
      ...logging,
      forget: logging.forget.flatMap((id) => {
        const marker = this.ctx.db.normalizeId("chunkMarkers", id);
        return marker === null ? [] : [marker];
      }),
    });
  }

  async refuse(error: unknown): Promise<Error | undefined> {
    return await new Meter(this.ctx).refuse(error);
  }

  kind(table: string, name: string): Kind | undefined {
    return this.kinds.get(`${table}\u0000${name}`);
  }

  #row(field: string): Row {
    const row = this.rows.get(field);
    if (row === undefined) throw hostedError("EMBEDDED_INVARIANT", "a held field's row unhanded");
    return row;
  }

  #kind(table: string, name: string): Kind {
    const kind = this.kind(table, name);
    if (kind === undefined) throw hostedError("EMBEDDED_INVARIANT", `${table}.${name} is held`);
    return kind;
  }

  /** One field as `chunks.drafted` folds it. */
  static #asked(this: void, each: Holds, row: Row) {
    const { place, kind, own, unstarted, named, read, digest, viewed, leaves, logged } = each;
    return {
      ...place,
      kind,
      value: row.value,
      digest,
      ...(read === row.value || digest === row.digest
        ? {}
        : {
            read,
            ...(viewed === undefined ? {} : { viewed }),
            ...(leaves === undefined || row.digest === leaves ? {} : { moved: true as const }),
          }),
      rest: row.rest,
      ...(row.entry === undefined ? {} : { entry: row.entry }),
      own: [own],
      ...(unstarted === undefined ? {} : { unstarted }),
      ...(named === undefined ? {} : { named }),
      framed: row.framed,
      logged,
      ...(row.room === undefined ? {} : { room: row.room }),
    };
  }

  /** A draft's writes made in this transaction: no chunked document names another by id, so a
   * draft's insert is written whole and its patches and deletes name stored documents alone. */
  async #write(
    writes: FunctionReturnType<typeof internal.chunks.drafted>["writes"],
  ): Promise<void> {
    const { db } = this.ctx;
    for (const write of writes) {
      const table = CHUNKED.find((chunked) => chunked === write.table);
      if (table === undefined)
        throw hostedError("EMBEDDED_INVARIANT", `a draft wrote ${write.table}`);
      if (write.kind === "insert") {
        const doc: unknown = write.doc;
        if (!Stale.#fields(table, doc))
          throw hostedError("EMBEDDED_INVARIANT", "a draft inserted no document");
        await db.insert(table, doc);
        continue;
      }
      const id = db.normalizeId(table, write.id);
      if (id === null) throw hostedError("EMBEDDED_INVARIANT", "a draft wrote no document");
      if (write.kind === "delete") await db.delete(table, id);
      else
        await db.patch(table, id, {
          ...Stale.#document(write.set),
          ...Object.fromEntries(write.unset.map((key: string) => [key, undefined])),
        });
    }
  }

  /** A drafted document's fields, which the draft wrote as its table's schema types them, as
   * `Draft` holds its own documents. */
  static #fields<T extends Chunked>(this: void, _table: T, doc: unknown): doc is Fields<T> {
    return typeof doc === "object" && doc !== null;
  }

  /** A drafted patch's fields, which the draft wrote as its table's schema types them. */
  static #document(this: void, fields: unknown): Record<string, never> {
    const out: Record<string, never> = {};
    for (const [key, value] of Object.entries(Object(fields))) Reflect.set(out, key, value);
    return out;
  }
}
