import { encodeRoots } from "../../sequence/v2/roots";
import type { Value } from "convex/values";
import { decodeResolved, encodeEntry, type Failure, resolvedBytes } from "../../sequence/op";
import { FOLD } from "../../sequence/v2/integrate";
import { Mint } from "../../sequence/v2/mint";
import { Edit as Op2Edit } from "../../sequence/v2/ops";
import { Writer } from "../../sequence/id";
import { Op } from "../../sequence/v2/ops";
import type { Text } from "../../sequence/v2/text";
import { Hashes } from "../../sequence/v2/view";
import { LIMITS } from "../../lib/limits";
import { Meter } from "../meter";
import type { Id, MutationCtx } from "../server";
import type { Based } from "./answers";
import { Bytes } from "./bytes";
import { Compile } from "./compile";
import type { Fresh, Head, Placing, Row } from "./fields";
import { Floors } from "./floors";
import { Log } from "./log";
import { Retention } from "./retention";
import { Sweeps } from "./sweeps";
import { Rows } from "./rows";
import { Texts } from "./texts";
import { Collect } from "../../sequence/v2/collect";
import { Drops, Walk } from "./drops";
import { Named } from "./named";
import type { Handles } from "./handles";
import { Search } from "./search";
import { Ancestry } from "./ancestry";
import { Descent } from "./descent";
import { Store } from "./store";
import { Tops } from "./tops";
import { Writes } from "./writes";
import type { Cut } from "../../../../../docs/spec/fields/drops.yaml";
import type { Merged, Unplaceable } from "../../../../../docs/spec/fields/merge.yaml";
import type { Line } from "../../../../../docs/spec/fields/sequencer.yaml";
import type { Pairs } from "../../../../../docs/spec/sync/reclaim.yaml";

/** What the placements of one transaction left: the seq reached and the entries logged. */
interface Placed {
  readonly seq: number;
  readonly rows: Row[];
}

/**
 * The sequencer's placement of a text's records at its head ({@link Merged}): each
 * record's edits placed by `integrate` on its writer's branch, the writer's own, as one entry a
 * record; then, once for the transaction, the pages the placements changed written as rows of the
 * new version, the replaced rows stamped, one `versions` row, one log page and the head row. A
 * Head's edits are placed as its writer's own (the Head law), minted under its Head writer.
 */
export class Place {
  constructor(
    private readonly ctx: MutationCtx,
    private readonly handles: Handles | undefined,
  ) {}

  /**
   * One batch of queued records `waiting`, at most what the meter leaves room for.
   * See {@link Unplaceable}, {@link Line} and {@link Cut}.
   */
  async batch(
    doc: Head | Fresh,
    waiting: readonly {
      readonly record: Placing;
      readonly entry?: Id<"queue">;
      /** Refused whole for this failure, as one whose placement alone crosses a limit is. */
      readonly refused?: Failure | undefined;
    }[],
  ): Promise<void> {
    const reclaims = await this.#ancestry(waiting.map(({ record }) => record.writer));
    const pins = new Map<string, number>();
    for (const { record } of waiting)
      pins.set(
        record.hex,
        Math.min(pins.get(record.hex) ?? Number.POSITIVE_INFINITY, record.pin ?? record.base),
      );
    const head = await Descent.open(
      this.ctx.db,
      doc,
      reclaims.flatMap(([writer, ancestors]): (readonly [Writer, number])[] =>
        ancestors.length === 0
          ? [[writer, pins.get(writer.hex) ?? 0]]
          : [writer, ...ancestors].map((each) => [each, 0]),
      ),
    );
    const meter = new Meter(this.ctx);
    const lined = new Meter(this.ctx, Meter.LINE);
    for (const [writer, ancestors] of reclaims)
      for (const ancestor of ancestors) await head.run((text) => text.reclaim(ancestor, writer));
    const rows: Row[] = [];
    let seq = doc.seq;
    // The batch's log page is one document: a record whose row would carry it past Convex's
    // bound waits for the next batch.
    let bytes = Log.page(doc.field);
    const fits = (row: Row): boolean => bytes + Log.row(row) <= LIMITS.documentBytes;
    for (const [at, { record, entry, refused }] of waiting.entries()) {
      if (at > 0 && (await lined.spent())) break;
      const placed = seq + 1;
      const edits = decodeResolved(Bytes.of(record.changes));
      let row =
        refused !== undefined
          ? undefined
          : await head.fit(
              (text) => Place.#place(text, record, edits, placed),
              at === 0 ? meter : lined,
              fits,
            );
      // A record whose placement alone crosses a Convex limit is refused: a Head that writes
      // nothing, which its device archives, never placed in part. A later one waits.
      if (row === undefined && at > 0) break;
      row ??= Rows.refused(record, placed, refused ?? Rows.limited, fits);
      bytes += Log.row(row);
      seq = placed;
      rows.push(row);
      await this.ctx.db.insert("placements", {
        field: doc.field,
        hex: record.hex,
        counter: record.counter,
        seq,
      });
      if (record.merged && row.head !== undefined)
        await this.ctx.db.insert("replaced", {
          field: doc.field,
          hex: record.hex,
          counter: record.counter,
          entry: row.entry,
        });
      if (entry === undefined) continue;
      await Named.release(this.ctx.db, entry);
      await this.ctx.db.delete(entry);
    }
    if (rows.length === 0) return;
    const floors = await new Floors(this.ctx.db).row(doc.field);
    const kept = floors?.floor ?? 0;
    const floor = await Retention.settle(
      this.ctx.db,
      doc.field,
      await Retention.floor(this.ctx.db, doc, kept, seq),
      kept,
      lined,
    );
    // A field swept at its floor holds nothing a drop or purge may take until the floor moves:
    // every later delete lands past the floor, and every later drop too.
    const swept = doc.swept === floor;
    await head.standing.expiring(head.text, floor);
    await head.run((text) => Drops.expire(text, floor));
    const due = new Walk();
    let whole = swept || (await head.walk((text) => Drops.due(text, floor, due), lined));
    const free = await Named.free(this.ctx.db, doc.field, due.runs);
    // As many of the runs due as the page has room for: the rest drop in a later batch.
    const room = LIMITS.documentBytes - bytes;
    let count = free.length;
    const weigh = (count: number): number =>
      Log.row(Rows.dropped(seq + 1, [new Op([], { kind: "drop", runs: free.slice(0, count) })]));
    while (count > 0 && weigh(count) > room) count = Math.floor((count * room) / weigh(count));
    const dropped = free.slice(0, count);
    for (const run of dropped) await head.run((text) => Drops.drop(text, [run], seq + 1));
    if (dropped.length > 0) {
      seq += 1;
      const at = seq;
      rows.push(Rows.dropped(at, [new Op([], { kind: "drop", runs: dropped })]));
    }
    const purge = new Walk();
    let outstanding = doc.droppedAt;
    if (dropped.length > 0) outstanding = Math.min(outstanding ?? seq, seq);
    const walks =
      !swept &&
      outstanding !== undefined &&
      outstanding <= floor &&
      outstanding <= (await head.read((text) => text.overrides.least()));
    const walked = walks && (await head.walk((text) => Drops.purge(text, floor, purge), lined));
    let settled = walked;
    if (walks)
      for (const [at, group] of purge.writers.entries()) {
        const span = Drops.span(group);
        if (span === undefined) continue;
        let answered = false;
        for (let page = 0; !answered; page += 1) {
          if ((at > 0 || page > 0) && (await lined.spent())) break;
          answered = await head.standing.page(...span, at === 0 && page === 0 ? meter : lined);
        }
        Drops.decide(head.text, purge, group);
        if (!answered) {
          settled = false;
          break;
        }
      }
    whole = (!walks || settled) && whole;
    let taken = settled;
    for (const [at, [first, len]] of purge.runs.entries()) {
      const took = await head.fit(
        (text) => {
          Collect.purge(text.order, first, len);
          return true;
        },
        at === 0 ? meter : lined,
        Boolean,
      );
      if (took === undefined) {
        whole = false;
        taken = false;
        break;
      }
    }
    if (taken) outstanding = Number.isFinite(purge.least) ? purge.least : undefined;
    const left = dropped.length < due.runs.length || purge.stays > 0 || !whole;
    await this.#publish(doc, head, { seq, rows }, left ? undefined : floor, outstanding);
    if (floor > kept) {
      await Floors.move(this.ctx.db, doc.field, floor, floors);
      await Sweeps.wake(this.ctx, doc.field, floor);
    }
  }

  /**
   * Each of `writers` with every writer its root pushed as before a reclaim
   * ({@link Pairs}, `Text.reclaim`), whose frame it takes: its records are placed on its
   * whole branch. The head's aliases hold each reclaim once taken, so a later batch finds it there
   * and takes nothing again.
   */
  async #ancestry(
    writers: readonly ArrayBuffer[],
  ): Promise<(readonly [Writer, readonly Writer[]])[]> {
    const ancestry = new Ancestry(this.ctx.db);
    const out = new Map<string, readonly [Writer, readonly Writer[]]>();
    for (const bytes of writers) {
      const writer = new Writer(Bytes.of(bytes));
      if (!out.has(writer.hex)) out.set(writer.hex, [writer, await ancestry.of(writer)]);
    }
    return [...out.values()];
  }

  /**
   * A hosted write's record, placed at the head in its mutation's own transaction: the loads a
   * signal ran its placement again for.
   */
  async hosted(doc: Head | Fresh, record: Placing): Promise<number> {
    const head = await Descent.open(this.ctx.db, doc, [
      [new Writer(Bytes.of(record.writer)), record.pin ?? record.base],
    ]);
    const seq = doc.seq + 1;
    const edits = decodeResolved(Bytes.of(record.changes));
    const row = await head.run((text) => Place.#place(text, record, edits, seq));
    await this.#publish(
      doc,
      head,
      { seq, rows: [row] },
      undefined,
      doc.droppedAt,
      doc._id === undefined,
    );
    return head.signals;
  }

  /**
   * A hosted write of a text (`Hosted`), compiled where it is placed: the write law's changes
   * against `B`, the head as it renders (`read`), resolved on the head itself, opened lazily, so
   * the hosted read loaded none of its order. Answers the scalars it minted, or nothing when it
   * changes nothing.
   */
  async compiled(
    doc: Head | Fresh,
    writer: Writer,
    counter: number,
    clock: number,
    read: Based,
    written: Value,
  ): Promise<number | undefined> {
    const changes = Compile.changes(doc.field, read.text ?? "", read.marks, written);
    if (changes.length === 0) return undefined;
    const head = await Descent.open(this.ctx.db, doc, [[writer, doc.seq]]);
    const seq = doc.seq + 1;
    const placed = await head.run((text) => {
      const resolving = { writer, base: doc.seq, pin: doc.seq, seq: FOLD, own: true, names: false };
      const edits = text
        .clone()
        .resolve(changes, resolving, new Mint(writer, clock))
        .map((form) => new Op2Edit([], form));
      if (edits.length === 0) return undefined;
      Compile.logged(true, edits, resolvedBytes(edits));
      const record: Placing = {
        field: doc.field,
        writer: Bytes.buffer(writer.bytes),
        hex: writer.hex,
        counter,
        base: doc.seq,
        clock,
        merged: true,
        changes: new ArrayBuffer(0),
      };
      const row = Place.#place(text, record, edits, seq);
      return { row, mints: edits.reduce((sum, edit) => sum + edit.minted, 0) };
    });
    if (placed === undefined) return undefined;
    // A hosted write reads nothing a push or a batch writes but the field's value: its floor
    // moves by its mutation's pass (`sequencer.write`), past the pins its devices raised since the
    // last placement.
    await this.#publish(doc, head, { seq, rows: [placed.row] }, undefined, doc.droppedAt);
    return placed.mints;
  }

  /** Place `record`, whose edits are `edits`, at `seq`: its entry as the log keeps it. */
  static #place(
    this: void,
    text: Text,
    record: Placing,
    edits: readonly Op2Edit[],
    seq: number,
  ): Row {
    const writer = new Writer(Bytes.of(record.writer));
    const pin = record.pin ?? record.base;
    const op = { next: 0 };
    const ops: Op[] = [];
    for (const edit of edits)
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
      refused: undefined,
      root: undefined,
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
      changes: Rows.strip(edits),
      pin,
      entry: Bytes.buffer(entry),
    };
  }

  /** Write the version the placements reached: its rows, its root, its log page and the head. */
  async #publish(
    doc: Head | Fresh,
    head: Descent,
    { seq, rows }: Placed,
    swept: number | undefined,
    droppedAt: number | undefined,
    first = false,
  ): Promise<void> {
    if (rows.length === 0) return;
    const db = this.ctx.db;
    const store = head.store;
    store.stamp(seq);
    const roots = await head.run((text) => text.persist(store, new Hashes()));
    const carried = await store.carry(roots);
    if (doc.search !== undefined) await head.view(roots);
    await store.flush();
    const text = head.text;
    const encoded = Bytes.buffer(encodeRoots(roots));
    const pages = (doc.pages ?? 0) + store.pages;
    const rich = text.rich !== undefined;
    await Tops.write(db, doc.field, seq, encoded, pages, rich);
    const tracks = await head.standing.persist(db, text);
    const mark = Log.mark();
    await db.insert("logPages", {
      field: doc.field,
      first: doc.seq + 1,
      last: seq,
      mark,
      ...(doc.mark === undefined ? {} : { prev: doc.mark }),
      rows: Rows.rooted(rows, Texts.root(roots, rich)),
    });
    if (doc._id === undefined) await Writes.zero(db, doc.field, doc.kind);
    await Writes.move(db, doc, {
      seq,
      mark,
      roots: encoded,
      carried,
      pages,
      stored: Store.plus(Store.plus(doc.stored, store.stored), tracks),
      shown: Store.plus(doc.shown, store.shown),
      ...(swept === undefined ? {} : { swept }),
      droppedAt,
    });
    if (doc.search !== undefined)
      await new Search(this.ctx, this.handles).place(
        doc,
        await head.read((read) => read.render()),
        first,
      );
  }
}
