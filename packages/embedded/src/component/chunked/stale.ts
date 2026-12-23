import type { FunctionReturnType } from "convex/server";

import { Rows } from "../../lib/rows";
import { api, internal } from "../_generated/api";
import type { Doc, MutationCtx } from "../server";
import { Meter } from "../meter";
import { Room } from "../room";
import { Folder } from "./fold";
import { type Folded, Holder } from "./holder";
import { Frames } from "../frames";
import { type Entry, Log } from "./log";
import { ConvexStore, type Chunked, type Fields } from "./store";
import type { Address } from "../../sequence/chunk/fold";
import type { Version } from "./version";
import type {
  Booked,
  Ask,
  Checked,
  Entered,
  Holds,
  Kept,
  Marked,
  Row,
  Source,
  Stored,
} from "./source";
import { Unpushed } from "./unpushed";
import { Amends } from "../sequenced/amends";

import { hostedError } from "../../lib/error";
import { LIMITS } from "../../lib/limits";
import { Paged } from "../../server/paged";
import type { Kind } from "../../sequence/schema";
import type { Hold } from "../../../../../docs/spec/fields/log.yaml";
import type { Ranged } from "../../../../../docs/spec/runtime/limits/transactions.yaml";
import type { Stale as StaleLaw } from "../../../../../docs/spec/runtime/meta.yaml";
import type { Cut, Versioned } from "../../../../../docs/spec/fields/merge.yaml";

type Drafted = FunctionReturnType<typeof internal.chunks.drafted>;
/** {@link Hold} */
interface Rowed {
  readonly each: Holds;
  readonly row: Row;
}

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

/** {@link Hold}, {@link StaleLaw} */
export class Stale implements Source {
  constructor(
    private readonly ctx: MutationCtx,
    private readonly rows: ReadonlyMap<string, Row>,
    private readonly kinds: Rows<Kind>,
    private readonly room: Room,
  ) {}

  get now(): bigint {
    return this.ctx.meta.getSnapshotTs();
  }

  /** {@link Hold} */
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
    let read: Pick<Checked, "writer" | "stood" | "at"> | undefined;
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
      stood: read.stood,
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

  gone(field: string): boolean {
    return this.#row(field).gone === true;
  }

  async bodies(
    field: string,
    incs: number[],
    version: Version,
    address?: Address,
  ): Promise<Doc<"chunkBodies">[] | null> {
    return await this.ctx.runQuery(
      api.chunks.bodies,
      { field, incs, version, ...(address === undefined ? {} : { address: [...address] }) },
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

  /** {@link Hold} {@link Cut} */
  async hold(
    fields: readonly Holds[],
    keep: { bytes: number; documents: number },
  ): Promise<{ held: ReadonlySet<string>; entered: readonly Entered[] }> {
    const kept = { ...keep };
    const snapped: Rowed[] = [];
    const stepped: Rowed[] = [];
    for (const each of fields) {
      const row = this.#row(each.place.field);
      if (row.gone === true) {
        kept.bytes += each.logged;
        kept.documents += 1;
      } else if (each.start.kind === "step") stepped.push({ each, row });
      else snapped.push({ each, row });
    }
    const held = new Set<string>();
    const entered: Entered[] = [];
    if (snapped.length === 0 && stepped.length === 0) return { held, entered };
    const reserve = { bytesWritten: 0, documentsWritten: 0 };
    const meter = new Meter(this.ctx);
    const left = await meter.residual({
      bytesWritten: kept.bytes,
      documentsWritten: kept.documents,
    });
    const room = { bytesWritten: left.bytesWritten, documentsWritten: left.documentsWritten };
    const ordered = Stale.#byRow(snapped);
    const pages: { page: Rowed[]; drafted: Drafted }[] = [];
    for (let from = 0; from < ordered.length;) {
      const page = ordered.slice(from);
      const drafted = await this.ctx.runQuery(
        internal.chunks.drafted,
        { fields: Paged.encode(page.map(({ each, row }) => Stale.#asked(each, row))), room },
        { useStaleSnapshot: true },
      );
      if (drafted.full) return { held, entered: Stale.#unfolded([...snapped, ...stepped]) };
      const answered = Paged.decode(drafted.answers).length;
      if (answered === 0)
        throw hostedError("EMBEDDED_INVARIANT", "a push's hold answered no field");
      room.bytesWritten -= drafted.written.bytes + drafted.reserve.bytesWritten;
      room.documentsWritten -= drafted.written.documents + drafted.reserve.documentsWritten;
      pages.push({ page, drafted });
      from += answered;
    }
    const amends = new Amends(this.ctx.db);
    for (const { page, drafted } of pages) {
      await this.#write(Paged.decode(drafted.writes));
      for (const { writer, counter, code } of Paged.decode(drafted.flips))
        await amends.file({ writer, counter, kind: "flipped", code });
      reserve.bytesWritten += drafted.reserve.bytesWritten;
      reserve.documentsWritten += drafted.reserve.documentsWritten;
      await this.#entered(
        page,
        Paged.decode(drafted.answers),
        Paged.decode(drafted.taken),
        held,
        entered,
      );
    }
    if (stepped.length > 0) {
      const live = Stale.#byRow(stepped);
      const store = new ConvexStore(
        this.ctx,
        new Map(live.map(({ each }) => [each.place.field, each.place.rowId])),
        Meter.plus(reserve, { bytesWritten: kept.bytes, documentsWritten: kept.documents }),
      );
      const folded = await new Holder(store, new Frames(this.ctx.db)).run(
        Paged.encode(live.map(({ each, row }) => Stale.#asked(each, row))),
      );
      reserve.bytesWritten += folded.reserve.bytesWritten;
      reserve.documentsWritten += folded.reserve.documentsWritten;
      await this.#entered(live, folded.answers, folded.taken, held, entered);
    }
    await new Meter(this.ctx).hold(
      Meter.plus(reserve, { bytesWritten: kept.bytes, documentsWritten: kept.documents }),
    );
    return { held, entered };
  }

  static #byRow(this: void, holding: readonly Rowed[]): Rowed[] {
    const rows = new Rows<Rowed[]>();
    for (const one of holding) {
      const { table, rowId } = one.each.place;
      rows.group(table, rowId, one);
    }
    return [...rows.entries()].flatMap(([, , each]) => each);
  }

  /** {@link Hold} */
  async #entered(
    page: readonly Rowed[],
    answers: Folded["answers"],
    taken: Folded["taken"],
    held: Set<string>,
    entered: Entered[],
  ): Promise<void> {
    for (const [at, answer] of answers.entries()) {
      const one = page[at];
      if (one === undefined)
        throw hostedError("EMBEDDED_INVARIANT", "a hold answered past its ask");
      const { each, row } = one;
      if (row.room !== undefined) await this.room.folded(each.place, taken[at] ?? [], row.room);
      if (!answer.held) continue;
      held.add(each.place.field);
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

  /** {@link Versioned} */
  static #unfolded(this: void, holding: readonly Rowed[]): Entered[] {
    return holding.flatMap(({ each, row }) => {
      if (Folder.commutes(each.kind, each.own)) return [];
      const { table, rowId, name } = each.place;
      const version = { counter: row.entry?.counter ?? 0, nonce: ConvexStore.nonce() };
      return [{ table, rowId, name, version, present: row.present, kind: each.kind }];
    });
  }

  /** {@link Hold}, {@link Ranged} */
  async mark(marks: Marked, verdicts: readonly Kept[], admitted: Booked): Promise<void> {
    await (await admitted.receipts(marks.writer)).hold(verdicts);
    await new Log(new ConvexStore(this.ctx), admitted).mark({
      ...marks,
      forget: marks.forget.flatMap((id) => {
        const marker = this.ctx.db.normalizeId("chunkMarkers", id);
        return marker === null ? [] : [marker];
      }),
    });
    await admitted.file();
    await admitted.close();
  }

  /** {@link Hold} */
  async log(writer: string, rows: Entry["rows"]): Promise<void> {
    const store = new ConvexStore(this.ctx);
    await new Log(store, store).insert(writer, rows);
  }

  async refuse(error: unknown): Promise<Error | undefined> {
    return await new Meter(this.ctx).refuse(error);
  }

  kind(table: string, name: string): Kind | undefined {
    return this.kinds.get(table, name);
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

  static #asked(this: void, each: Holds, row: Row) {
    const { place, kind, own, start, named, read, digest, viewed, leaves, logged } = each;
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
      ...(start.kind === "unstarted" ? { unstarted: true as const } : {}),
      ...(named === undefined ? {} : { named }),
      framed: row.framed,
      logged,
      ...(row.room === undefined ? {} : { room: row.room }),
    };
  }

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

  static #fields<T extends Chunked>(this: void, _table: T, doc: unknown): doc is Fields<T> {
    return typeof doc === "object" && doc !== null;
  }

  static #document(this: void, fields: unknown): Record<string, never> {
    const out: Record<string, never> = {};
    for (const [key, value] of Object.entries(Object(fields))) Reflect.set(out, key, value);
    return out;
  }
}
