import { decodeRoots, encodeRoots } from "../../sequence/v2/roots";
import { decodeResolved, encodeEntry } from "../../sequence/op";
import { EmbeddedInvariantError } from "../../lib/error";
import { type Id as Ident, Writer } from "../../sequence/id";
import { Op } from "../../sequence/v2/ops";
import type { Text } from "../../sequence/v2/text";
import { Collect } from "../../sequence/v2/collect";
import { Hashes } from "../../sequence/v2/view";
import { Meter } from "../meter";
import type { Doc, Id, MutationCtx } from "../server";
import { Branch } from "./branch";
import { Bytes } from "./bytes";
import type { Head, Placing, Row } from "./fields";
import { Retention } from "./retention";
import { Drops } from "./drops";
import { Search } from "./search";
import { Store } from "./store";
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

  /** The head's text, and the store its version's rows are read and written through. */
  async #open(doc: Head): Promise<{ text: Text; store: Store<MutationCtx["db"]> }> {
    if (doc.roots === undefined)
      throw new EmbeddedInvariantError("sequencer: a text with no roots");
    const store = new Store(this.ctx.db, doc.field, "", doc.seq);
    const text = await Branch.open(
      store,
      decodeRoots(Bytes.of(doc.roots)),
      Tracks.decode(doc.tracks),
    );
    return { text, store };
  }

  /** One batch of queued records `waiting`, at most what the meter leaves room for. */
  async batch(
    doc: Head,
    waiting: readonly { readonly record: Doc<"records">; readonly entry: Id<"queue"> }[],
  ): Promise<void> {
    const { text, store } = await this.#open(doc);
    const meter = new Meter(this.ctx);
    const rows: Row[] = [];
    let seq = doc.seq;
    for (const [at, { record, entry }] of waiting.entries()) {
      if (at > 0 && !(await meter.reserve(Meter.STEP))) break;
      seq += 1;
      rows.push(Place.#place(text, record, seq));
      await this.ctx.db.delete(entry);
    }
    if (rows.length === 0) return;
    const retention = new Retention(this.ctx);
    const floor = await retention.floor(doc, seq);
    const dropped = Drops.drop(text, floor, seq + 1);
    if (dropped.length > 0) {
      seq += 1;
      rows.push(Place.#drop(text, seq, dropped));
    }
    Drops.purge(text, floor);
    await this.#publish(doc, text, store, { seq, rows }, floor);
    await retention.collect(doc.field, floor, meter);
  }

  /** A drop's entry: the deployment's, taking `runs` out of every view at `seq` (§8.3). */
  static #drop(this: void, text: Text, seq: number, runs: [Ident, number][]): Row {
    const writer = Writer.deployment();
    const entry = encodeEntry({
      seq,
      writer,
      counter: 0,
      headOf: undefined,
      root: text.root(new Hashes()),
      ops: [],
      resolved: [new Op(0, { kind: "drop", runs })],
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
    const { text, store } = await this.#open(doc);
    const seq = doc.seq + 1;
    await this.#publish(
      doc,
      text,
      store,
      { seq, rows: [Place.#place(text, record, seq)] },
      doc.floor,
    );
  }

  /** Place `record` at `seq`: its entry as the log keeps it. */
  static #place(this: void, text: Text, record: Placing, seq: number): Row {
    const writer = new Writer(Bytes.of(record.writer));
    // Its writer's overrides its pin reached were expired in its `B`, so they are here (§3.5).
    if (record.pin !== undefined) Collect.expire(text, writer, record.pin);
    const op = { next: 0 };
    const ops: Op[] = [];
    for (const edit of decodeResolved(Bytes.of(record.changes)))
      if (edit.form.kind === "text")
        for (const placed of text.place(
          edit.form.edit,
          { writer, base: record.base, seq, own: true, names: true },
          op,
        ))
          ops.push(new Op(edit.container, { kind: "text", op: placed.op }));
    const head = record.merged ? undefined : { writer, counter: record.counter };
    const author = head === undefined ? writer : Writer.head(writer, record.counter);
    const counter = head === undefined ? record.counter : 0;
    const entry = encodeEntry({
      seq,
      writer: author,
      counter,
      headOf: head,
      root: text.root(new Hashes()),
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
      changes: record.changes,
      entry: Bytes.buffer(entry),
    };
  }

  /** Write the version the placements reached: its rows, its root, its log page and the head. */
  async #publish(
    doc: Head,
    text: Text,
    store: Store<MutationCtx["db"]>,
    { seq, rows }: Placed,
    floor: number,
  ): Promise<void> {
    if (rows.length === 0) return;
    const db = this.ctx.db;
    store.stamp(seq);
    const roots = text.persist(store, new Hashes());
    await store.flush();
    const held = { overrides: text.overrides, marks: text.marks };
    await Tops.write(db, doc.field, seq, roots, held);
    await db.insert("logPages", { field: doc.field, first: doc.seq + 1, last: seq, rows });
    await db.patch(doc._id, {
      seq,
      floor,
      roots: Bytes.buffer(encodeRoots(roots)),
      tracks: Tracks.encode(held),
    });
    if (doc.search !== undefined) await new Search(this.ctx).write(doc.search, text.render());
  }
}
