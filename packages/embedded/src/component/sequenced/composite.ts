import { EmbeddedInvariantError } from "../../lib/error";
import { LIMITS } from "../../lib/limits";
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
import { Rows } from "./rows";
import { Overlay } from "./overlay";
import { Rendered } from "./rendered";
import { Retention } from "./retention";
import { Sweeps } from "./sweeps";
import { Rope } from "./rope";
import { Splices } from "./splices";
import { Store } from "./store";
import { Tops } from "./tops";

/** A record a batch places, and the queue entry it leaves: none for a hosted write's. */
interface Waiting {
  readonly record: Placing;
  readonly entry?: Id<"queue">;
}

/**
 * A field of any kind but text on the v2 `Field` (docs/laws/component.md), as the deployment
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
        /** The writers it succeeded, nearest first, and the one their frames are moved into yet. */
        readonly ancestors: readonly Writer[];
        moved: Writer | undefined;
      }
    | undefined;

  constructor(
    private readonly db: D,
    private readonly name: string,
    private readonly kind: Kind,
    private readonly tops = new Tops(db, name),
    private readonly ancestry = new Ancestry(db),
  ) {}

  /**
   * `B` at `standing` with `folds`, the writer's records it lacks, in counter order: the newest
   * version at or below it, the log stepped up to it (the writer's own entries placed as its own,
   * every other applied), each fold placed at `FOLD` past its place. A record standing on the
   * floor's state (`stand`, docs/laws/retention.md) reads it with every override and
   * own-authored-delete mark at or below the floor taken out, as the head takes them out.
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
      const version = Kinds.version(await this.tops.row(standing));
      const { field, store } = await kinds.open(version);
      const ancestors = await this.ancestry.of(writer);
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
        ancestors,
        moved: undefined,
      };
      this.#held = held;
    }
    for (; held.folded < folds.length; held.folded++) {
      const folded = folds[held.folded] as Folded;
      Composite.#move(held, folded.writer ?? writer);
      Composite.fold(held.field, writer, folded, held.folded);
    }
    Composite.#move(held, writer);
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

  /**
   * A reclaimed writer's frame becomes its successor's (docs/laws/retention.md, `Field.reclaim`)
   * once the records it placed past the base are folded as its own.
   */
  static #move(
    this: void,
    held: {
      readonly field: Field;
      readonly ancestors: readonly Writer[];
      moved: Writer | undefined;
    },
    writer: Writer,
  ): void {
    if (held.ancestors.length === 0 || held.moved?.equals(writer) === true) return;
    held.moved = writer;
    Composite.#succeed(held.field, writer, held.ancestors);
  }

  /**
   * `owner`, the writer or one of `ancestors` (the writers it succeeded, nearest first), takes the
   * frame of every ancestor older than it: the frame its device authored its records on, and the
   * one the head placed them on (`Composite.#reclaim`).
   */
  static #succeed(this: void, field: Field, owner: Writer, ancestors: readonly Writer[]): void {
    for (const ancestor of ancestors.slice(ancestors.findIndex((held) => held.equals(owner)) + 1))
      field.reclaim(ancestor, owner);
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
      if (ancestors.length > 0) Composite.#succeed(field, owner, ancestors);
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

  /**
   * Take every writer's overrides and own-authored-delete marks placed at or below `floor` out of
   * `field`.
   */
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

  /**
   * The field a frame names: its own pages, and every other page the version's, read whole; and
   * the pages the frame carried, by key.
   */
  static async open<D extends QueryCtx["db"]>(
    this: void,
    db: D,
    name: string,
    kind: Kind,
    frame: Uint8Array,
  ): Promise<{ readonly field: Field; readonly pages: ReadonlyMap<string, Page> }> {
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
    return { field: Field.open(kind, nodes, tops), pages: own };
  }

  /**
   * Place `waiting` at `doc`'s head, as many as `meter` leaves room for, each merged on its
   * writer's branch or as its Head; then the drops the floor allows as one entry of the
   * deployment's, the purge, one version, one log page and the head row. A hosted write's record
   * leaves no queue entry, and moves no floor but by its mutation's floor pass (`sequencer.write`);
   * the pages its compile read (`pages`, by key) are not read again.
   */
  static async place(
    this: void,
    ctx: MutationCtx,
    doc: Head,
    kind: Kind,
    waiting: readonly Waiting[],
    hosted: boolean,
    pages?: ReadonlyMap<string, Page>,
  ): Promise<void> {
    const db = ctx.db;
    const meter = new Meter(ctx);
    const kinds = new Kinds(db, doc.field, kind);
    const version = Kinds.head(doc);
    const opened = await kinds.open(version, pages);
    const store = opened.store;
    let head = opened.field;
    const before = Rendered.encode(head.value());
    await Composite.#reclaim(db, head, waiting);
    // The batch's log page is one document: the records are placed on a copy first, and those whose
    // rows would carry the page past Convex's bound wait for the next batch, the head then taking
    // the ones before them. A first record that cannot fit alone is refused (docs/laws/fields.md,
    // Refusal).
    const trial = head.clone();
    const placed: Row[] = [];
    let bytes = Log.page(doc.field);
    let over = false;
    for (const [at, { record }] of waiting.entries()) {
      if (at > 0 && !(await meter.reserve(Meter.STEP))) break;
      const row = Composite.#place(trial, record, doc.seq + at + 1);
      if (bytes + Log.row(row) > LIMITS.documentBytes) {
        over = true;
        break;
      }
      bytes += Log.row(row);
      placed.push(row);
    }
    // Only a record past the page left the copy ahead of what the batch takes.
    const first = waiting[0];
    if (!over) head = trial;
    else if (placed.length === 0 && first !== undefined) {
      const refused = { ...Rows.refused(first.record, doc.seq + 1), clock: 0 };
      bytes += Log.row(refused);
      placed.push(refused);
    } else
      for (const [at, { record }] of waiting.slice(0, placed.length).entries())
        Composite.#place(head, record, doc.seq + at + 1);
    const rows: Row[] = [];
    let seq = doc.seq;
    for (const [at, { record, entry }] of waiting.entries()) {
      if (at >= placed.length) break;
      seq += 1;
      const row = placed[at];
      if (row === undefined) break;
      rows.push(row);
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
    const floors = await new Floors(db).row(doc.field);
    const kept = floors?.floor ?? 0;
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
      const due = head.drops(floor, queued?.needs ?? Number.POSITIVE_INFINITY);
      // As many of the drops due as the page has room for: the rest drop in a later batch.
      const room = LIMITS.documentBytes - bytes;
      const weigh = (count: number): number => Log.row(Rows.dropped(seq + 1, due.slice(0, count)));
      let count = due.length;
      while (count > 0 && weigh(count) > room) count = Math.floor((count * room) / weigh(count));
      const ops = due.slice(0, count);
      if (ops.length > 0) {
        seq += 1;
        const at = seq;
        ops.forEach((op, index) => head.apply(op, new Tag(at, index), undefined));
        rows.push(Rows.dropped(at, ops));
      }
      head.purge(floor);
    }
    const written = await Kinds.write(db, doc.field, store, head, seq, version.pages);
    await db.insert("logPages", {
      field: doc.field,
      first: doc.seq + 1,
      last: seq,
      rows: Rows.rooted(rows, head.root(new Hashes())),
    });
    if (doc.seq === 0 && seq > 0) await Rendered.started(db, doc);
    await db.patch(doc._id, { seq, tops: Bytes.buffer(written.tops), pages: written.pages });
    const value = head.value();
    const rope = await Rope.open(db, doc.field);
    await rope.apply(Splices.of(before, Rendered.encode(value)));
    await rope.write(seq);
    if (!hosted && floor > kept) {
      await Floors.move(db, doc.field, floor, floors);
      await Sweeps.wake(ctx, doc.field, floor);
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
  static #place(this: void, head: Field, record: Placing, seq: number): Row {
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
      root: undefined,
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
}
