import { EmbeddedInvariantError } from "../../lib/error";
import { Reader } from "../../lib/reader";
import { Writer as Bytes2 } from "../../lib/writer";
import { Writer } from "../../sequence/id";
import { decodeEntry, decodeResolved, encodeEntry } from "../../sequence/op";
import type { Kind } from "../../sequence/schema";
import { Codec } from "../../sequence/v2/codec";
import { Field } from "../../sequence/v2/field";
import { FOLD } from "../../sequence/v2/integrate";
import { Mint } from "../../sequence/v2/mint";
import { Op } from "../../sequence/v2/ops";
import { OrderPage } from "../../sequence/v2/order";
import { Key, type Nodes, type Page } from "../../sequence/v2/store";
import { Tag } from "../../sequence/v2/tag";
import { Hashes, ViewPage } from "../../sequence/v2/view";
import { Meter } from "../meter";
import type { Id, MutationCtx, QueryCtx } from "../server";
import { Ancestry } from "./ancestry";
import type { Folded } from "./branch";
import { Bytes } from "./bytes";
import type { Head, Placing, Row } from "./fields";
import { Floors } from "./floors";
import { Kinds } from "./kinds";
import { Log } from "./log";
import { Overlay } from "./overlay";
import { Rendered } from "./rendered";
import { Retention } from "./retention";
import { Rope } from "./rope";
import { Splices } from "./splices";
import { Store } from "./store";

/** A record a batch places, and the queue entry it leaves: none for a hosted write's. */
interface Waiting {
  readonly record: Placing;
  readonly entry?: Id<"queue">;
}

/**
 * A field of any kind but text on the v2 `Field` (architecture v2 §5.1, wave 3), as the deployment
 * reads and places it: held whole, within the inline bounds. `B` is the version at the record's
 * base, the log stepped to it and the writer's records folded on (`read`), handed to the compile as
 * a frame of the pages it changed (`frame`, `open`); a batch places records at the head, writes
 * one version and one log page (`place`). Entries carry the canonical v2 ops (`resolved`) and no
 * positional ones, which is what a device applies.
 */
export class Composite<D extends QueryCtx["db"] = QueryCtx["db"]> {
  /** The last `B` read, which a later batch-mate's read at the same base folds on from. */
  #held:
    | {
        readonly standing: number;
        readonly stand: number | undefined;
        folded: number;
        readonly version: number;
        readonly field: Field;
        /** The version's pages, every one read. */
        readonly store: Store<D>;
        /**
         * The pages its frames wrote: a persist keeps the keys it wrote in the field's nodes, so a
         * later frame of the same `B` names them, and carries them too.
         */
        readonly overlay: Overlay;
      }
    | undefined;

  constructor(
    private readonly db: D,
    private readonly name: string,
    private readonly kind: Kind,
  ) {}

  /**
   * `B` at `standing` with `folds`, the writer's records it lacks, in counter order: the newest
   * version at or below it, the log stepped up to it (the writer's own entries placed as its own,
   * every other applied), each fold placed at `FOLD` past its place. A record standing on the
   * floor's state (`stand`, §8.3) reads it with every override and FIX 4 mark at or below the
   * floor taken out, as the head takes them out.
   */
  async read(
    writer: Writer,
    standing: number,
    folds: readonly Folded[],
    stand: number | undefined,
    whole: boolean,
  ): Promise<{ readonly frame: Uint8Array; readonly field: Field }> {
    let held = this.#held;
    if (
      held === undefined ||
      held.standing !== standing ||
      held.stand !== stand ||
      held.folded > folds.length
    ) {
      const kinds = new Kinds(this.db, this.name, this.kind);
      const version = await kinds.version(standing);
      const { field, store } = await kinds.open(version);
      const ancestors = await new Ancestry(this.db).of(writer);
      for (const row of await new Log(this.db, this.name).rows(version.seq, standing))
        Composite.step(field, writer, row, ancestors);
      if (stand !== undefined) Composite.expire(field, stand);
      held = {
        standing,
        stand,
        folded: 0,
        version: version.seq,
        field,
        store,
        overlay: new Overlay(),
      };
      this.#held = held;
    }
    for (; held.folded < folds.length; held.folded++)
      Composite.fold(held.field, writer, folds[held.folded] as Folded, held.folded);
    return {
      frame: Composite.frame(
        held.version,
        held.field,
        held.overlay,
        whole ? held.store : undefined,
      ),
      field: held.field,
    };
  }

  /** One logged entry, as the writer's branch takes it: placed when its own, applied otherwise. */
  static step(
    this: void,
    field: Field,
    writer: Writer,
    row: Row,
    ancestors: readonly Writer[] = [],
  ): void {
    const entry = decodeEntry(Bytes.of(row.entry));
    const owner = entry.headOf?.writer ?? entry.writer;
    const own = owner.equals(writer) || ancestors.some((ancestor) => ancestor.equals(owner));
    if (own && row.changes !== undefined) {
      const author = entry.headOf === undefined ? owner : entry.writer;
      field.place(
        decodeResolved(Bytes.of(row.changes)),
        {
          writer: owner,
          base: row.base,
          pin: row.pin ?? row.base,
          seq: entry.seq,
          own: true,
          names: false,
        },
        new Mint(author, row.clock ?? 0),
      );
      return;
    }
    entry.resolved.forEach((op, index) =>
      field.apply(op, new Tag(entry.seq, index), entry.headOf?.writer),
    );
  }

  /** Fold the writer's record `folded`, the `at`-th of its `O`, onto `field`. */
  static fold(this: void, field: Field, writer: Writer, folded: Folded, at: number): void {
    const owner = folded.writer ?? writer;
    const author = folded.merged === false ? Writer.head(owner, folded.counter) : owner;
    field.place(
      folded.edits,
      {
        writer: owner,
        base: folded.base,
        pin: folded.pin,
        seq: FOLD + at,
        own: true,
        names: false,
      },
      new Mint(author, folded.clock ?? 0),
    );
  }

  /** Take every writer's overrides and FIX 4 marks placed at or below `floor` out of `field`. */
  static expire(this: void, field: Field, floor: number): void {
    const [overrides, marks] = field.frames();
    const writers = new Map<string, Writer>();
    for (const [held] of overrides) writers.set(held.hex, held);
    for (const held of marks) writers.set(held.hex, held);
    for (const held of writers.values()) field.expire(held, floor);
  }

  /**
   * `B` as the compile receives it: the version it stands on, its tops once the pages it changed
   * are written to memory, and those pages, `u64(version) lp(tops) count (key ‖ lp(page))*`. Every
   * other page is the version's: carried too when `store` holds them, the `B` of a field its record
   * writes, so its compile reads none of them again in the push that read them; read by its key
   * otherwise.
   */
  static frame(
    this: void,
    version: number,
    field: Field,
    overlay: Overlay = new Overlay(),
    store?: Store,
  ): Uint8Array {
    const tops = field.clone().persist(overlay, new Hashes());
    const written = [...overlay.written(), ...(store?.held() ?? [])];
    return Bytes2.encode((out) => {
      out.count(version);
      out.bytes(tops);
      out.count(written.length);
      for (const [key, page] of written) {
        key.write(out);
        out.bytes(page.encode());
      }
    });
  }

  /** The field a frame names: its own pages, and every other page the version's, read whole. */
  static async open<D extends QueryCtx["db"]>(
    this: void,
    db: D,
    name: string,
    kind: Kind,
    frame: Uint8Array,
  ): Promise<Field> {
    const reader = new Reader(frame);
    const version = Codec.number(reader, "a frame's version");
    const tops = reader.bytes().slice();
    const own = new Map<string, Page>();
    for (let count = reader.count(); count > 0; count--) {
      const key = Key.read(reader);
      const bytes = reader.bytes().slice();
      own.set(
        key.key,
        key.position.tree === "order" ? OrderPage.decode(bytes) : ViewPage.decode(bytes),
      );
    }
    reader.finish();
    const store = new Store(db, name, "", version);
    store.indexed = false;
    const nodes: Nodes = {
      read: (key) => own.get(key.key) ?? store.read(key),
      write: () => {
        throw new EmbeddedInvariantError("sequencer: a frame written");
      },
      retire: () => undefined,
      drop: () => undefined,
    };
    const fetch = async (keys: readonly Key[]): Promise<void> => {
      let level = keys;
      while (level.length > 0) {
        const pages = await Promise.all(
          level.map(async (key) => own.get(key.key) ?? (await store.fetch(key))),
        );
        level = pages.flatMap(Store.children);
      }
    };
    const directory = Field.directory(tops);
    await fetch(directory === undefined ? [] : [directory]);
    await fetch(Field.roots(nodes, tops).flatMap((held) => Store.tops(held)));
    return Field.open(kind, nodes, tops);
  }

  /**
   * Place `waiting` at `doc`'s head, as many as `meter` leaves room for, each merged on its
   * writer's branch or as its Head; then the drops the floor allows as one entry of the
   * deployment's, the purge, one version, one log page and the head row. A hosted write's record
   * leaves no queue entry, and moves no floor but by a pass of its own (`Retention.wake`).
   */
  static async place(
    this: void,
    ctx: MutationCtx,
    doc: Head,
    kind: Kind,
    waiting: readonly Waiting[],
    hosted: boolean,
  ): Promise<void> {
    const db = ctx.db;
    const meter = new Meter(ctx);
    const kinds = new Kinds(db, doc.field, kind);
    const version = Kinds.head(doc);
    const { field: head, store } = await kinds.open(version);
    const before = Rendered.encode(head.value());
    await Composite.#reclaim(db, head, waiting);
    const hashes = new Hashes();
    const rows: Row[] = [];
    let seq = doc.seq;
    for (const [at, { record, entry }] of waiting.entries()) {
      if (at > 0 && !(await meter.reserve(Meter.STEP))) break;
      seq += 1;
      rows.push(Composite.#place(head, record, seq, hashes));
      if (entry === undefined) continue;
      await db.insert("placements", {
        field: doc.field,
        hex: record.hex,
        counter: record.counter,
        seq,
      });
      await db.delete(entry);
    }
    if (rows.length === 0) return;
    const kept = await new Floors(db).of(doc.field);
    const floor = hosted
      ? kept
      : await Retention.settle(
          db,
          doc.field,
          await Retention.floor(db, doc, kept, seq),
          kept,
          meter,
        );
    if (!hosted) {
      Composite.expire(head, floor);
      const queued = await db
        .query("queue")
        .withIndex("by_field_and_needs", (q) => q.eq("field", doc.field))
        .first();
      const ops = head.drops(floor, queued?.needs ?? Number.POSITIVE_INFINITY);
      if (ops.length > 0) {
        seq += 1;
        const at = seq;
        ops.forEach((op, index) => head.apply(op, new Tag(at, index), undefined));
        rows.push(Composite.#drop(head, at, ops, hashes));
      }
      head.purge(floor);
    }
    const written = await Kinds.write(db, doc.field, store, head, seq, version.pages);
    await db.insert("logPages", { field: doc.field, first: doc.seq + 1, last: seq, rows });
    await db.patch(doc._id, { seq, tops: Bytes.buffer(written.tops), pages: written.pages });
    const value = head.value();
    const rope = await Rope.open(db, doc.field);
    await rope.apply(Splices.of(before, Rendered.encode(value)));
    await rope.write(seq);
    if (hosted) await Retention.wake(ctx, doc.field);
    else if (floor > kept) {
      await Floors.move(db, doc.field, floor);
      await Retention.sweep(ctx, doc.field, floor);
    }
  }

  /** Give each record's writer the frame of every writer its root pushed as before a reclaim. */
  static async #reclaim(
    this: void,
    db: MutationCtx["db"],
    head: Field,
    waiting: readonly Waiting[],
  ): Promise<void> {
    const ancestry = new Ancestry(db);
    const seen = new Set<string>();
    for (const { record } of waiting) {
      const writer = new Writer(Bytes.of(record.writer));
      if (seen.has(writer.hex)) continue;
      seen.add(writer.hex);
      for (const ancestor of await ancestry.of(writer)) head.reclaim(ancestor, writer);
    }
  }

  /** Place `record` at `seq`: its entry as the log keeps it. */
  static #place(this: void, head: Field, record: Placing, seq: number, hashes: Hashes): Row {
    const writer = new Writer(Bytes.of(record.writer));
    const pin = record.pin ?? record.base;
    const of = record.merged ? undefined : { writer, counter: record.counter };
    const author = of === undefined ? writer : Writer.head(writer, record.counter);
    const clock = of === undefined ? record.clock : 0;
    const placed = head.place(
      decodeResolved(Bytes.of(record.changes)),
      { writer, base: record.base, pin, seq, own: true, names: true },
      new Mint(author, clock),
    );
    const entry = encodeEntry({
      seq,
      writer: author,
      counter: of === undefined ? record.counter : 0,
      headOf: of,
      root: head.root(hashes),
      ops: [],
      resolved: placed.map(([path, held]) => new Op(path, held.op)),
    });
    return {
      seq,
      base: record.base,
      writer: Bytes.buffer(author.bytes),
      counter: of === undefined ? record.counter : 0,
      ...(of === undefined
        ? {}
        : { head: { writer: Bytes.buffer(writer.bytes), counter: record.counter } }),
      changes: record.changes,
      pin,
      clock,
      entry: Bytes.buffer(entry),
    };
  }

  /** The drops `ops`, applied at `seq`, as the deployment's entry. */
  static #drop(this: void, head: Field, seq: number, ops: readonly Op[], hashes: Hashes): Row {
    const writer = Writer.deployment();
    const entry = encodeEntry({
      seq,
      writer,
      counter: 0,
      headOf: undefined,
      root: head.root(hashes),
      ops: [],
      resolved: [...ops],
    });
    return {
      seq,
      base: seq - 1,
      writer: Bytes.buffer(writer.bytes),
      counter: 0,
      entry: Bytes.buffer(entry),
    };
  }
}
