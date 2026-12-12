import type { FunctionReturnType } from "convex/server";

import { api, internal } from "../_generated/api";
import type { Doc, Id, MutationCtx } from "../server";
import { Meter } from "../meter";
import { Room } from "../room";
import { Receipts } from "../sequenced/receipts";
import { Folder } from "./fold";
import { Log } from "./log";
import { ConvexStore, type Chunked, type Fields } from "./store";
import type { Version } from "./version";
import type { Ask, Checked, Entered, Holds, Kept, Logs, Row, Source, Stored } from "./source";
import { Unpushed } from "./unpushed";

type Drafted = FunctionReturnType<typeof internal.chunks.drafted>;
import { hostedError } from "../../lib/error";
import { LIMITS } from "../../lib/limits";
import { Paged } from "../../server/paged";
import type { Kind } from "../../sequence/schema";
import type { Behind, Hold } from "../../../../../docs/spec/fields/log.yaml";
import type { Stale as StaleLaw } from "../../../../../docs/spec/runtime/meta.yaml";
import type { Versioned } from "../../../../../docs/spec/fields/merge.yaml";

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
  /** {@link Hold}: the writer's admission row as the check's stale view read it, by which the log
   * reads it again: none before a check, or where that view found none. */
  #admitted: Id<"admissions"> | undefined;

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
      this.#admitted ??= this.#admission(rest.writer.admissions);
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
   * writes this transaction makes, a page of rows a query; every one where they fit what the
   * transaction has left past the log of the fields it keeps, else none, each keeping its log for
   * the settle; a field whose row is gone keeps its log. */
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
    const rows = new Map<string, { each: Holds; row: Row }[]>();
    for (const one of holding) {
      const key = `${one.each.place.table}\u0000${one.each.place.rowId}`;
      rows.set(key, [...(rows.get(key) ?? []), one]);
    }
    const ordered = [...rows.values()].flat();
    const reserve = { bytesWritten: 0, documentsWritten: 0 };
    const meter = new Meter(this.ctx);
    const left = await meter.residual({
      bytesWritten: kept.bytes,
      documentsWritten: kept.documents,
    });
    const room = { bytesWritten: left.bytesWritten, documentsWritten: left.documentsWritten };
    const pages: { page: typeof ordered; drafted: Drafted }[] = [];
    for (let from = 0; from < ordered.length;) {
      const page = ordered.slice(from);
      const drafted = await this.ctx.runQuery(
        internal.chunks.drafted,
        { fields: Paged.encode(page.map(({ each, row }) => Stale.#asked(each, row))), room },
        { useStaleSnapshot: true },
      );
      if (drafted.full) return { held, entered: Stale.#unfolded(holding) };
      const answered = Paged.decode(drafted.answers).length;
      if (answered === 0)
        throw hostedError("EMBEDDED_INVARIANT", "a push's hold answered no field");
      room.bytesWritten -= drafted.written.bytes + drafted.reserve.bytesWritten;
      room.documentsWritten -= drafted.written.documents + drafted.reserve.documentsWritten;
      pages.push({ page, drafted });
      from += answered;
    }
    for (const { page, drafted } of pages) {
      await this.#write(Paged.decode(drafted.writes));
      for (const { writer, counter, code } of Paged.decode(drafted.flips))
        await new Receipts(this.ctx.db, writer).flip(counter, code);
      reserve.bytesWritten += drafted.reserve.bytesWritten;
      reserve.documentsWritten += drafted.reserve.documentsWritten;
      const taken = Paged.decode(drafted.taken);
      for (const [at, answer] of Paged.decode(drafted.answers).entries()) {
        const one = page[at];
        if (one === undefined)
          throw hostedError("EMBEDDED_INVARIANT", "a hold answered past its ask");
        const { each, row } = one;
        if (!answer.held) throw Unpushed.encode({ kind: "held" });
        held.add(each.place.field);
        if (row.room !== undefined)
          await new Room(this.ctx).folded(each.place, taken[at] ?? [], row.room);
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
    }
    await new Meter(this.ctx).hold(
      Meter.plus(reserve, { bytesWritten: kept.bytes, documentsWritten: kept.documents }),
    );
    return { held, entered };
  }

  /** {@link Versioned} */
  static #unfolded(this: void, holding: readonly { each: Holds; row: Row }[]): Entered[] {
    return holding.flatMap(({ each, row }) => {
      if (Folder.commutes(each.kind, each.own)) return [];
      const { table, rowId, name } = each.place;
      const version = { counter: row.entry?.counter ?? 0, nonce: ConvexStore.nonce() };
      return [{ table, rowId, name, version, present: row.present, kind: each.kind }];
    });
  }

  /** {@link Hold}: the receipts' verdicts, the writer's marks and the rows no hold folded. */
  async log(logs: Logs, verdicts: readonly Kept[]): Promise<void> {
    await new Receipts(this.ctx.db, logs.writer).hold(verdicts);
    const admitted =
      this.#admitted === undefined ? null : await this.ctx.db.get("admissions", this.#admitted);
    await new Log(new ConvexStore(this.ctx)).write(
      {
        ...logs,
        forget: logs.forget.flatMap((id) => {
          const marker = this.ctx.db.normalizeId("chunkMarkers", id);
          return marker === null ? [] : [marker];
        }),
      },
      true,
      admitted?.writer === logs.writer ? admitted : undefined,
    );
  }

  /** The admission row's id among a stale view's documents of the writer. */
  #admission(docs: readonly unknown[]): Id<"admissions"> | undefined {
    const id: unknown = Reflect.get(Object(docs[0]), "_id");
    return (typeof id === "string" && this.ctx.db.normalizeId("admissions", id)) || undefined;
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
  async #write(writes: Drafted["writes"][number]): Promise<void> {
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
