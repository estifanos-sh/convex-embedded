import { encodeRoots } from "../../sequence/v2/roots";
import type { Value } from "convex/values";
import { decodeResolved, encodeEntry, resolvedBytes } from "../../sequence/op";
import { FOLD } from "../../sequence/v2/integrate";
import { Mint } from "../../sequence/v2/mint";
import { Edit as Op2Edit } from "../../sequence/v2/ops";
import { type Id as Ident, Writer } from "../../sequence/id";
import { Op } from "../../sequence/v2/ops";
import type { Text } from "../../sequence/v2/text";
import { Hashes } from "../../sequence/v2/view";
import { LIMITS } from "../../lib/limits";
import { Meter } from "../meter";
import type { Doc, Id, MutationCtx } from "../server";
import type { Based } from "./answers";
import { Bytes } from "./bytes";
import { Compile } from "./compile";
import type { Head, Placing, Row } from "./fields";
import { Floors } from "./floors";
import { Log } from "./log";
import { Retention } from "./retention";
import { Sweeps } from "./sweeps";
import { Rows } from "./rows";
import { Texts } from "./texts";
import { Drops } from "./drops";
import { Named } from "./named";
import { Search } from "./search";
import { Ancestry } from "./ancestry";
import { Descent } from "./descent";
import { Tops } from "./tops";
import { Tracks } from "./tracks";

/** What the placements of one transaction left: the seq reached and the entries logged. */
interface Placed {
  readonly seq: number;
  readonly rows: Row[];
}

/**
 * The sequencer's placement of a text's records at its head (architecture v2 §4.1, §5.2): each
 * record's edits placed by FugueMax on its writer's branch, the writer's own, as one entry a
 * record; then, once for the transaction, the pages the placements changed written as rows of the
 * new version, the replaced rows stamped, one `versions` row, one log page and the head row. A
 * Head's edits are placed as its writer's own (the Head law), minted under its Head writer.
 */
export class Place {
  constructor(private readonly ctx: MutationCtx) {}

  /** One batch of queued records `waiting`, at most what the meter leaves room for. */
  async batch(
    doc: Head,
    waiting: readonly { readonly record: Doc<"records">; readonly entry: Id<"queue"> }[],
  ): Promise<void> {
    const head = Descent.open(this.ctx.db, doc);
    const meter = new Meter(this.ctx);
    await this.#reclaim(
      head,
      waiting.map(({ record }) => record.writer),
    );
    const named = new Named(this.ctx.db);
    const rows: Row[] = [];
    let seq = doc.seq;
    // The batch's log page is one document: a record whose row would carry it past Convex's
    // bound waits for the next batch.
    let bytes = Log.page(doc.field);
    const fits = (row: Row): boolean => bytes + Log.row(row) <= LIMITS.documentBytes;
    for (const [at, { record, entry }] of waiting.entries()) {
      if (at > 0 && !(await meter.reserve(Meter.STEP))) break;
      const placed = seq + 1;
      let row = await head.fit((text) => Place.#place(text, record, placed), meter, fits);
      // A record whose placement alone crosses a Convex limit is refused (D12): a Head that
      // writes nothing, which its device archives, never placed in part. A later one waits.
      if (row === undefined && at > 0) break;
      row ??= await head.run((text) => Place.#refuse(text, record, placed));
      bytes += Log.row(row);
      seq = placed;
      rows.push(row);
      await this.ctx.db.insert("placements", {
        field: doc.field,
        hex: record.hex,
        counter: record.counter,
        seq,
      });
      await this.ctx.db.delete(entry);
      await named.unfile(record._id);
    }
    if (rows.length === 0) return;
    const kept = await new Floors(this.ctx.db).of(doc.field);
    const floor = await Retention.settle(
      this.ctx.db,
      doc.field,
      await Retention.floor(this.ctx.db, doc, kept, seq),
      kept,
      meter,
    );
    const due = await head.run((text) => {
      Drops.expire(text, floor);
      return Drops.due(text, floor);
    });
    const free = await named.free(doc.field, due);
    // As many of the runs due as the page has room for: the rest drop in a later batch.
    const room = LIMITS.documentBytes - bytes;
    let count = free.length;
    while (count > 0 && Log.row(Place.#dropRow(seq + 1, free.slice(0, count))) > room)
      count = Math.floor((count * room) / Log.row(Place.#dropRow(seq + 1, free.slice(0, count))));
    const dropped = free.slice(0, count);
    if (dropped.length > 0) await head.run((text) => Drops.drop(text, dropped, seq + 1));
    if (dropped.length > 0) {
      seq += 1;
      const at = seq;
      rows.push(await head.run((text) => Place.#drop(text, at, dropped)));
    }
    await head.run((text) => Drops.purge(text, floor));
    await this.#publish(doc, head, { seq, rows });
    if (floor > kept) {
      await Floors.move(this.ctx.db, doc.field, floor);
      await Sweeps.wake(this.ctx, doc.field, floor);
    }
  }

  /**
   * Give each of `writers` the frame of every writer its root pushed as before a reclaim (§3.5,
   * `Text.reclaim`): its records are placed on its whole branch. The head's aliases hold each
   * reclaim once taken, so a later batch finds it there and takes nothing again.
   */
  async #reclaim(head: Descent, writers: readonly ArrayBuffer[]): Promise<void> {
    const ancestry = new Ancestry(this.ctx.db);
    const seen = new Set<string>();
    for (const bytes of writers) {
      const writer = new Writer(Bytes.of(bytes));
      if (seen.has(writer.hex)) continue;
      seen.add(writer.hex);
      for (const ancestor of await ancestry.of(writer))
        await head.run((text) => text.reclaim(ancestor, writer));
    }
  }

  /** A drop's entry: the deployment's, taking `runs` out of every view at `seq` (§8.3). */
  static #drop(this: void, text: Text, seq: number, runs: [Ident, number][]): Row {
    return Place.#dropRow(seq, runs);
  }

  /** A drop's row, its root `root`: a root's 32 bytes when only its size is asked. */
  static #dropRow(
    this: void,
    seq: number,
    runs: readonly [Ident, number][],
    root?: Uint8Array,
  ): Row {
    const writer = Writer.deployment();
    const entry = encodeEntry({
      seq,
      writer,
      counter: 0,
      headOf: undefined,
      root,
      ops: [],
      resolved: [new Op([], { kind: "drop", runs: [...runs] })],
    });
    return {
      seq,
      base: seq - 1,
      writer: Bytes.buffer(writer.bytes),
      counter: 0,
      entry: Bytes.buffer(entry),
    };
  }

  /** A hosted write's record, placed at the head in its mutation's own transaction. */
  async hosted(doc: Head, record: Placing): Promise<void> {
    const head = Descent.open(this.ctx.db, doc);
    const seq = doc.seq + 1;
    const row = await head.run((text) => Place.#place(text, record, seq));
    await this.#publish(doc, head, { seq, rows: [row] });
    await Retention.wake(this.ctx, doc.field);
  }

  /**
   * `record` refused at `seq` for crossing a Convex limit: a Head entry of its Head writer that
   * writes nothing, so its writer's branch holds none of it and its device archives its version.
   */
  static #refuse(this: void, text: Text, record: Placing, seq: number): Row {
    const writer = new Writer(Bytes.of(record.writer));
    const author = Writer.head(writer, record.counter);
    const entry = encodeEntry({
      seq,
      writer: author,
      counter: 0,
      headOf: { writer, counter: record.counter },
      root: undefined,
      ops: [],
      resolved: [],
    });
    return {
      seq,
      base: record.base,
      writer: Bytes.buffer(author.bytes),
      counter: 0,
      head: { writer: Bytes.buffer(writer.bytes), counter: record.counter },
      changes: Bytes.buffer(resolvedBytes([])),
      pin: record.pin ?? record.base,
      entry: Bytes.buffer(entry),
    };
  }

  /**
   * A hosted write of a text (`Hosted`), compiled where it is placed: the write law's changes
   * against `B`, the head as it renders (`read`), resolved on the head itself, opened lazily, so
   * the hosted read loaded none of its order. Answers the scalars it minted, or nothing when it
   * changes nothing.
   */
  async compiled(
    doc: Head,
    writer: Writer,
    counter: number,
    clock: number,
    read: Based,
    written: Value,
  ): Promise<number | undefined> {
    const changes = Compile.changes(doc.field, read.text ?? "", read.marks, written);
    if (changes.length === 0) return undefined;
    const head = Descent.open(this.ctx.db, doc);
    const seq = doc.seq + 1;
    const placed = await head.run((text) => {
      const resolving = { writer, base: doc.seq, pin: doc.seq, seq: FOLD, own: true, names: false };
      const edits = text
        .clone()
        .resolve(changes, resolving, new Mint(writer, clock))
        .map((form) => new Op2Edit([], form));
      if (edits.length === 0) return undefined;
      Compile.logged(true, edits);
      const record: Placing = {
        field: doc.field,
        writer: Bytes.buffer(writer.bytes),
        hex: writer.hex,
        counter,
        base: doc.seq,
        clock,
        merged: true,
        changes: Bytes.buffer(resolvedBytes(edits)),
      };
      const row = Place.#place(text, record, seq);
      return { row, mints: edits.reduce((sum, edit) => sum + edit.minted, 0) };
    });
    if (placed === undefined) return undefined;
    // A hosted write reads nothing a push or a batch writes but the field's value: its floor
    // moves by a pass of its own, past the pins its devices raised since the last placement.
    await this.#publish(doc, head, { seq, rows: [placed.row] });
    await Retention.wake(this.ctx, doc.field);
    return placed.mints;
  }

  /** Place `record` at `seq`: its entry as the log keeps it. */
  static #place(this: void, text: Text, record: Placing, seq: number): Row {
    const writer = new Writer(Bytes.of(record.writer));
    const pin = record.pin ?? record.base;
    const op = { next: 0 };
    const ops: Op[] = [];
    for (const edit of decodeResolved(Bytes.of(record.changes)))
      if (edit.form.kind === "text" || edit.form.kind === "mark")
        for (const placed of text.place(
          edit.form,
          { writer, base: record.base, pin, seq, own: true, names: true },
          op,
        ))
          ops.push(new Op(edit.path, placed.op));
    const head = record.merged ? undefined : { writer, counter: record.counter };
    const author = head === undefined ? writer : Writer.head(writer, record.counter);
    const counter = head === undefined ? record.counter : 0;
    const entry = encodeEntry({
      seq,
      writer: author,
      counter,
      headOf: head,
      root: undefined,
      ops: [],
      resolved: ops,
    });
    return {
      seq,
      base: record.base,
      writer: Bytes.buffer(author.bytes),
      counter,
      ...(head === undefined
        ? {}
        : { head: { writer: Bytes.buffer(writer.bytes), counter: record.counter } }),
      changes: Rows.strip(record.changes),
      pin,
      entry: Bytes.buffer(entry),
    };
  }

  /** Write the version the placements reached: its rows, its root, its log page and the head. */
  async #publish(doc: Head, head: Descent, { seq, rows }: Placed): Promise<void> {
    if (rows.length === 0) return;
    const db = this.ctx.db;
    const store = head.store;
    store.stamp(seq);
    const roots = await head.run((text) => text.persist(store, new Hashes()));
    await store.flush();
    const text = head.text;
    const held = { overrides: text.overrides, marks: text.marks };
    const pages = (doc.pages ?? 0) + store.pages;
    const rich = text.rich !== undefined;
    await Tops.write(db, doc.field, seq, roots, held, pages, rich);
    await db.insert("logPages", {
      field: doc.field,
      first: doc.seq + 1,
      last: seq,
      rows: Rows.rooted(rows, Texts.root(roots, rich)),
    });
    await db.patch(doc._id, {
      seq,
      roots: Bytes.buffer(encodeRoots(roots)),
      tracks: Tracks.encode(held),
      pages,
    });
    if (doc.search !== undefined)
      await new Search(this.ctx).write(doc.search, await head.run((read) => read.render()));
  }
}
