import { v } from "convex/values";

import { EmbeddedInvariantError } from "../lib/error";
import { sha256Bytes } from "../lib/sha";
import { Delta, scalars } from "../sequence/proto/delta";
import { Diff } from "../sequence/proto/diff";
import { Scalar, Writer } from "../sequence/proto/id";
import { Entry, Record } from "../sequence/proto/op";
import { Page, Tree } from "../sequence/proto/pages";
import { type Branch, type Logged, type Pending, Push } from "../sequence/proto/push";
import { Digest, Run } from "../sequence/proto/visible";
import { internal } from "./_generated/api";
import type { Doc, Id } from "./_generated/dataModel";
import {
  internalAction,
  internalMutation,
  internalQuery,
  type MutationCtx,
  mutation,
  query,
  type QueryCtx,
} from "./server";

// Protocol v19's prototype push, sequencer, feed and snapshot for text fields (`sequence/proto`).
// A record's handler runs in the application, between `ahead`, which answers the base `B` it
// reads, and `enqueue`, which compiles its write against that same `B` (model A), decides merge,
// Head or none, and queues it; a field's sequencer chain places the queue at the head in batches.
// A push reads only rows no other transaction writes, so pushes never conflict (finding 30). The
// log is one immutable page a batch, so a read of it costs the batches it spans, not the entries.

const buffer = (bytes: Uint8Array): ArrayBuffer => bytes.slice().buffer;
const bytes = (value: ArrayBuffer): Uint8Array => new Uint8Array(value);

/** The copy's base is rewritten once its spans weigh as much as it does, and this at least. */
const REBASE = 4096;
/** UTF-16 units of the copy's base a document holds. */
const PART = 1 << 18;

type Field = Doc<"protoFields">;
type Row = Doc<"protoLogPages">["rows"][number];

function equal(a: Uint8Array, b: Uint8Array): boolean {
  return a.length === b.length && a.every((byte, at) => byte === b[at]);
}

/** The digest `enqueue` checks the `B` that `ahead` handed over, and the seq it needs, against. */
function handoff(text: string, needs: number): string {
  return sha256Bytes(new TextEncoder().encode(`${needs}:${text}`));
}

/** Log pages a batch drops below the floor: one a batch writes, so the dead log drains. */
const PAY = 2;
/** Leaf pages a snapshot answer page carries, and the bytes past which it carries no more. */
const SNAPSHOT_PAGES = 256;
const SNAPSHOT_BYTES = 128 * 1024;
/** Garbage pages a collection step deletes. */
const COLLECT = 512;

class Fields {
  /** The document of each stored page this call loaded, by its hex id. */
  protected readonly loaded = new Map<string, Id<"protoPages">>();

  constructor(protected readonly db: QueryCtx["db"]) {}

  async row(field: string): Promise<Field | null> {
    return await this.db
      .query("protoFields")
      .withIndex("by_field", (q) => q.eq("field", field))
      .unique();
  }

  /**
   * The tree whose top is `top`, its page held inline as `head`: the field's head, or a snapshot's
   * held root.
   */
  tree(
    field: string,
    top: { id: ArrayBuffer; level: number } | undefined,
    count: number,
    head: ArrayBuffer | undefined,
  ): Tree {
    const inline = head === undefined ? undefined : Page.decode(bytes(head));
    return new Tree(
      async (id) => {
        if (inline !== undefined && equal(id, inline.id)) return inline;
        const page = await this.db
          .query("protoPages")
          .withIndex("by_field_and_id", (q) => q.eq("field", field).eq("id", buffer(id)))
          .first();
        if (page === null) throw new EmbeddedInvariantError("proto: a page the tree names");
        const decoded = Page.decode(bytes(page.data));
        this.loaded.set(decoded.key, page._id);
        return decoded;
      },
      top === undefined ? undefined : { id: bytes(top.id), level: top.level },
      count,
    );
  }

  static logged(row: Row): Logged {
    return {
      seq: row.seq,
      base: row.base,
      writer: bytes(row.writer),
      counter: row.counter,
      changes: row.changes === undefined ? undefined : bytes(row.changes),
      removed: row.removed,
      entry: bytes(row.entry),
      erased: row.erased,
      length: row.length,
    };
  }
}

/** The log's pages: each holds one sequencer batch's entries, in seq order. */
class Log {
  constructor(
    private readonly db: QueryCtx["db"],
    private readonly field: string,
  ) {}

  /** The pages past seq `after`, oldest first. */
  #pages(after: number) {
    return this.db
      .query("protoLogPages")
      .withIndex("by_field_and_last", (q) => q.eq("field", this.field).gt("last", after));
  }

  /**
   * The entries `(after, through]`: the pages past `after` through the first reaching `through`,
   * which exists before the read, so a page appended meanwhile is never in the range.
   */
  async range(after: number, through: number): Promise<Logged[]> {
    const out: Logged[] = [];
    if (through <= after) return out;
    for await (const page of this.#pages(after)) {
      for (const row of page.rows)
        if (row.seq > after && row.seq <= through) out.push(Fields.logged(row));
      if (page.last >= through) break;
    }
    return out;
  }

  /** The entries past `after`, at most `limit`, as the feed answers them. */
  async after(after: number, limit: number): Promise<Row[]> {
    const out: Row[] = [];
    for await (const page of this.#pages(after)) {
      for (const row of page.rows) if (row.seq > after && out.length < limit) out.push(row);
      if (out.length >= limit) break;
    }
    return out;
  }
}

class Writes extends Fields {
  constructor(protected override readonly db: MutationCtx["db"]) {
    super(db);
  }

  /**
   * Write the pages `tree` made that are not stored, and collect the stored pages it no longer
   * reaches: deleted in this transaction when no snapshot holds the tree, else queued until the
   * last hold closes. Only the head and held snapshots name pages, so a page the head drops and
   * no hold pins is garbage. The top page is never a document: every edit rewrites it, so it is
   * held inline in the field row (`head`), and a top that becomes a child when the tree grows
   * becomes a document then, as a stored page that becomes the top when it shrinks stops being
   * one. Answers what changed in the row.
   */
  async pages(doc: Field, tree: Tree): Promise<Partial<Field>> {
    const { written, dropped } = tree.changes();
    const key = (id: Uint8Array) =>
      Array.from(id, (byte) => byte.toString(16).padStart(2, "0")).join("");
    const was = doc.top === undefined ? undefined : key(bytes(doc.top.id));
    const top = tree.top === undefined ? undefined : await tree.page(tree.top.id);
    const now = top?.key;
    const fresh = new Set(written.map((page) => page.key));
    const gone = new Set(dropped.map((id) => key(id)));
    let created = 0;
    let reused = 0;
    let stored = doc.stored;
    let pages = doc.pages;
    const store = async (page: Page) => {
      const found = await this.db
        .query("protoPages")
        .withIndex("by_field_and_id", (q) => q.eq("field", doc.field).eq("id", buffer(page.id)))
        .first();
      if (found !== null) {
        reused++;
        // A page queued while a hold was open stays queued after the last hold closes, until its
        // scheduled collection runs; a page written again is live, whatever the holds now.
        await this.#revive(doc.field, page.id);
      } else {
        created++;
        stored++;
        await this.db.insert("protoPages", {
          field: doc.field,
          id: buffer(page.id),
          data: buffer(page.encode()),
        });
      }
    };
    const unstore = async (id: Uint8Array) => {
      const row = this.loaded.get(key(id));
      if (row === undefined) throw new EmbeddedInvariantError("proto: a dropped page not loaded");
      if (doc.holds > 0) await this.db.insert("protoGarbage", { field: doc.field, id: buffer(id) });
      else {
        await this.db.delete(row);
        stored--;
      }
    };
    for (const page of written)
      if (page.key !== now) {
        await store(page);
        pages++;
      }
    for (const id of dropped)
      if (key(id) !== was) {
        await unstore(id);
        pages--;
      }
    if (now !== was) {
      if (was !== undefined && !gone.has(was) && doc.head !== undefined) {
        await store(Page.decode(bytes(doc.head)));
        pages++;
      }
      if (top !== undefined && now !== undefined && !fresh.has(now)) {
        await unstore(top.id);
        pages--;
      }
    }
    return {
      top: tree.top === undefined ? undefined : { id: buffer(tree.top.id), level: tree.top.level },
      head: top === undefined ? undefined : buffer(top.encode()),
      count: tree.count,
      pages,
      written: doc.written + created,
      reused: doc.reused + reused,
      stored,
    };
  }

  /** A page a push writes again is live again: it leaves the garbage queue. */
  async #revive(field: string, id: Uint8Array): Promise<void> {
    for (const row of await this.db
      .query("protoGarbage")
      .withIndex("by_field_and_id", (q) => q.eq("field", field).eq("id", buffer(id)))
      .collect())
      await this.db.delete(row._id);
  }

  /** Raise the log's floor to `floor` and drop at most `limit` pages wholly below it. */
  async drop(doc: Field, floor: number, limit: number): Promise<Partial<Field>> {
    const dead = await this.db
      .query("protoLogPages")
      .withIndex("by_field_and_last", (q) => q.eq("field", doc.field).lt("last", floor))
      .take(limit);
    let rows = 0;
    for (const page of dead) {
      rows += page.rows.length;
      await this.db.delete(page._id);
    }
    return { floor, dropped: doc.dropped + rows };
  }

  /** Delete up to `COLLECT` queued garbage pages; answers whether any remain. */
  async collect(field: string): Promise<boolean> {
    const garbage = await this.db
      .query("protoGarbage")
      .withIndex("by_field", (q) => q.eq("field", field))
      .take(COLLECT + 1);
    let deleted = 0;
    for (const row of garbage.slice(0, COLLECT)) {
      const page = await this.db
        .query("protoPages")
        .withIndex("by_field_and_id", (q) => q.eq("field", field).eq("id", row.id))
        .first();
      if (page !== null) {
        await this.db.delete(page._id);
        deleted++;
      }
      await this.db.delete(row._id);
    }
    const doc = await this.row(field);
    if (doc !== null) await this.db.patch(doc._id, { stored: doc.stored - deleted });
    return garbage.length > COLLECT;
  }
}

/** Spans of one level that compose into one of the next. */
const SPAN = 16;
/**
 * Queued records one sequencer batch places at most: a batch is one mutation, held to Convex's
 * one-second limit. On a cloud deployment a batch of 16 ran about 160 ms, half of it fixed, and
 * under ten typists the cap, not the work, bounded throughput (finding 37).
 */
const BATCH = 32;
/** Spans and bases a batch collects below the oldest base it keeps, at most. */
const SWEEP = 8;

/**
 * The sequencer's copy of a field's text, as immutable documents a push reads without conflicting
 * with the sequencer that writes past them: bases (the whole text after a batch), level-0 spans
 * (one batch's composed change, keyed by its index and the seqs it runs between), and level-L
 * spans composing 16 consecutive level L−1 spans. canonical(S) is the newest base at or below
 * S, the cover of the whole batches past it (at most 15 spans a level), and the log rows of the
 * batch S falls inside. Every range a push reads ends at a document that exists before it.
 */
class Copy {
  constructor(
    protected readonly db: QueryCtx["db"],
    protected readonly field: string,
  ) {}

  /** The batches `[from, to)` as the fewest aligned spans, in order: `[level, index]`. */
  static cover(from: number, to: number): [number, number][] {
    const out: [number, number][] = [];
    let at = from;
    while (at < to) {
      let size = 1;
      let level = 0;
      while (at % (size * SPAN) === 0 && at + size * SPAN <= to) {
        size *= SPAN;
        level++;
      }
      out.push([level, at / size]);
      at += size;
    }
    return out;
  }

  async #base(seq: number): Promise<{ seq: number; batch: number; text: string } | undefined> {
    const newest = await this.db
      .query("protoBases")
      .withIndex("by_field_and_seq_and_part", (q) => q.eq("field", this.field).lte("seq", seq))
      .order("desc")
      .first();
    if (newest === null) return undefined;
    const parts = await this.db
      .query("protoBases")
      .withIndex("by_field_and_seq_and_part", (q) =>
        q.eq("field", this.field).eq("seq", newest.seq),
      )
      .collect();
    return { seq: newest.seq, batch: newest.batch, text: parts.map((part) => part.text).join("") };
  }

  protected async span(level: number, index: number): Promise<Doc<"protoSpans">> {
    const span = await this.db
      .query("protoSpans")
      .withIndex("by_field_and_level_and_index", (q) =>
        q.eq("field", this.field).eq("level", level).eq("index", index),
      )
      .unique();
    if (span === null) throw new EmbeddedInvariantError("proto: a span the cover names");
    return span;
  }

  /** canonical(seq), or nothing once the bases at or below it are collected. */
  async text(seq: number): Promise<string | undefined> {
    const base = await this.#base(seq);
    if (base === undefined) return undefined;
    if (base.seq === seq) return base.text;
    const holding = await this.db
      .query("protoSpans")
      .withIndex("by_field_and_level_and_to", (q) =>
        q.eq("field", this.field).eq("level", 0).gte("to", seq),
      )
      .first();
    if (holding === null) throw new EmbeddedInvariantError("proto: a seq past every batch");
    const end = holding.to === seq ? holding.index + 1 : holding.index;
    // A span holds its block's units from the block's start through its own, so a run of the
    // cover's units within one block is the window of the run's last: a document a run.
    const runs: { level: number; first: number; last: number }[] = [];
    for (const [level, index] of Copy.cover(base.batch, end)) {
      const run = runs.at(-1);
      if (
        run !== undefined &&
        run.level === level &&
        run.last + 1 === index &&
        Math.floor(index / SPAN) === Math.floor(run.last / SPAN)
      )
        run.last = index;
      else runs.push({ level, first: index, last: index });
    }
    const windows = await Promise.all(runs.map((run) => this.span(run.level, run.last)));
    let delta = new Delta();
    runs.forEach((run, at) => {
      const window = windows[at];
      const start = Math.floor(run.last / SPAN) * SPAN;
      for (let index = run.first; index <= run.last; index++) {
        const unit = window?.deltas[index - start];
        if (unit === undefined) throw new EmbeddedInvariantError("proto: a unit its window lacks");
        delta = delta.compose(Delta.decode(bytes(unit)));
      }
    });
    // The batch holding `seq` is one log page.
    if (holding.to !== seq)
      for (const row of await new Log(this.db, this.field).range(holding.from, seq))
        for (const change of Push.changes(Entry.decode(row.entry).ops))
          delta = delta.compose(Delta.of(change));
    return delta.apply(base.text);
  }
}

/** The copy as the sequencer and the seed write it. */
class Spans extends Copy {
  constructor(
    protected override readonly db: MutationCtx["db"],
    field: string,
  ) {
    super(db, field);
  }

  /** Write `text` as the base after `batch` batches, at `seq`. */
  async base(seq: number, batch: number, text: string): Promise<void> {
    const db = this.db;
    let at = 0;
    for (let part = 0; part === 0 || at < text.length; part++) {
      let end = Math.min(at + PART, text.length);
      const code = text.charCodeAt(end - 1);
      if (end < text.length && code >= 0xd800 && code < 0xdc00) end--;
      await db.insert("protoBases", {
        field: this.field,
        seq,
        batch,
        part,
        text: text.slice(at, end),
      });
      at = end;
    }
  }

  /**
   * Append batch `index`, from seq `from` to `to`, and compose every level it completes. A unit's
   * span holds its block's units from the block's start through its own, so it is written with
   * the window of the unit before it. Answers the bytes of the batch's own change.
   */
  async append(index: number, from: number, to: number, delta: Delta): Promise<number> {
    const encoded = delta.encode();
    await this.#unit(0, index, from, to, buffer(encoded));
    for (let level = 1, size = SPAN; (index + 1) % size === 0; level++, size *= SPAN) {
      // The block just completed is the window of its last unit, start to end.
      const lower = await this.span(level - 1, (index + 1) / (size / SPAN) - 1);
      let composed = new Delta();
      for (const unit of lower.deltas) composed = composed.compose(Delta.decode(bytes(unit)));
      await this.#unit(level, (index + 1) / size - 1, lower.start, to, buffer(composed.encode()));
    }
    return encoded.length;
  }

  async #unit(
    level: number,
    index: number,
    from: number,
    to: number,
    delta: ArrayBuffer,
  ): Promise<void> {
    const before = index % SPAN === 0 ? undefined : await this.span(level, index - 1);
    await this.db.insert("protoSpans", {
      field: this.field,
      level,
      index,
      from,
      to,
      start: before?.start ?? from,
      deltas: [...(before?.deltas ?? []), delta],
    });
  }

  /** Delete up to `SWEEP` spans and base parts no kept base reaches: those below `batch`. */
  async sweep(batch: number, seq: number): Promise<number> {
    const db = this.db;
    let left = SWEEP;
    for (let level = 0, size = 1; left > 0 && size <= batch; level++, size *= SPAN) {
      const dead = await db
        .query("protoSpans")
        .withIndex("by_field_and_level_and_index", (q) =>
          q
            .eq("field", this.field)
            .eq("level", level)
            .lt("index", Math.floor(batch / size)),
        )
        .take(left);
      for (const span of dead) await db.delete(span._id);
      left -= dead.length;
    }
    if (left > 0)
      for (const part of await db
        .query("protoBases")
        .withIndex("by_field_and_seq_and_part", (q) => q.eq("field", this.field).lt("seq", seq))
        .take(left)) {
        await db.delete(part._id);
        left--;
      }
    return SWEEP - left;
  }
}

/**
 * The log rows a push or a sequencer batch reads, contiguous from the lowest seq a record's branch
 * needed through `head`, with the rows a batch appends.
 */
class Rows {
  #rows: Logged[] = [];
  #start: number;

  constructor(
    private readonly db: QueryCtx["db"],
    private readonly field: string,
    head: number,
  ) {
    this.#start = head + 1;
  }

  async #load(from: number): Promise<void> {
    if (from >= this.#start) return;
    const earlier = await new Log(this.db, this.field).range(from - 1, this.#start - 1);
    this.#rows = [...earlier, ...this.#rows];
    this.#start = from;
  }

  /** The rows past `seq`. */
  async since(seq: number): Promise<Logged[]> {
    await this.#load(seq + 1);
    return this.#rows.filter((row) => row.seq > seq);
  }

  /** The row at `seq`, when the log keeps it. */
  async at(seq: number): Promise<Logged | undefined> {
    await this.#load(seq);
    return this.#rows.find((row) => row.seq === seq);
  }

  append(row: Logged): void {
    this.#rows.push(row);
  }
}

interface Answered {
  readonly outcome: string;
  readonly seq: number;
  readonly readyThrough: number;
}

/**
 * A replica's admission (§P6, §4.4): one row holding its cursor, its clock and the receipts its
 * device has not yet acknowledged, so a push reads and writes one document for all of it. A push
 * names the newest counter whose answer its device holds (`acked`); the receipts through it
 * retire, so the row keeps only the records in flight, a few at most. The claim names the field.
 */
class Replicas {
  private constructor(
    private readonly db: MutationCtx["db"],
    private readonly row: Doc<"protoReplicas"> | null,
    private readonly hex: string,
    private readonly field: string,
    private readonly claim: string,
    private readonly acked: number,
  ) {}

  static async open(
    db: MutationCtx["db"],
    hex: string,
    field: string,
    record: ArrayBuffer,
    acked: number,
  ): Promise<Replicas> {
    const row = await db
      .query("protoReplicas")
      .withIndex("by_writer", (q) => q.eq("writer", hex))
      .unique();
    const claim = sha256Bytes(
      new Uint8Array([...new TextEncoder().encode(field), 0, ...bytes(record)]),
    );
    return new Replicas(db, row, hex, field, claim, acked);
  }

  get #through(): number {
    return this.row?.readyThrough ?? -1;
  }

  /**
   * The answer a record gets without running: its receipt, a refusal of an acknowledged or
   * out-of-order counter, or of a clock below the replica's; nothing when it is admitted.
   */
  answer(record: Record): Answered | undefined {
    const readyThrough = this.#through;
    if (record.counter <= readyThrough) {
      const receipt = this.row?.receipts.find((held) => held.counter === record.counter);
      // A counter its device acknowledged is never sent again by a device that keeps its word.
      if (receipt === undefined) return { outcome: "acked", seq: 0, readyThrough };
      return {
        outcome: receipt.claim === this.claim ? receipt.outcome : "reclaimed",
        seq: receipt.seq,
        readyThrough,
      };
    }
    if (record.counter !== readyThrough + 1)
      return { outcome: "out-of-order", seq: 0, readyThrough };
    // A record minting below its replica's clock would reuse an id an earlier record minted.
    if (record.clock < (this.row?.clock ?? 0)) return { outcome: "clock", seq: 0, readyThrough };
    return undefined;
  }

  /** Settle an admitted record: its receipt joins those in flight, and its counter is ready. */
  async settle(record: Record, outcome: string, seq: number): Promise<Answered> {
    const receipt = {
      counter: record.counter,
      field: this.field,
      claim: this.claim,
      outcome,
      seq,
    };
    const fields = {
      readyThrough: record.counter,
      clock: record.clock + Record.minted(record.changes),
      receipts: [
        ...(this.row?.receipts ?? []).filter((held) => held.counter > this.acked),
        receipt,
      ],
    };
    if (this.row === null) await this.db.insert("protoReplicas", { writer: this.hex, ...fields });
    else await this.db.patch(this.row._id, fields);
    return { outcome, seq, readyThrough: record.counter };
  }
}

const SAMPLE = "abcdefghijklmnopqrstuvwxyz ";

export const create = mutation({
  args: { field: v.string() },
  returns: v.null(),
  handler: async (ctx, { field }) => {
    if ((await new Fields(ctx.db).row(field)) !== null) return null;
    await ctx.db.insert("protoFields", {
      field,
      seq: 0,
      count: 0,
      initial: 0,
      prior: 0,
      pages: 0,
      written: 0,
      reused: 0,
      stored: 0,
      dropped: 0,
      holds: 0,
      floor: 0,
      clock: 0,
      spans: { batches: 0, weight: 0, bases: [{ seq: 0, batch: 0 }] },
    });
    await new Spans(ctx.db, field).base(0, 0, "");
    if ((await ctx.db.query("protoSequencers").first()) === null)
      await ctx.db.insert("protoSequencers", { running: false, term: 0 });
    return null;
  },
});

/**
 * Append `chars` characters to a field no entry has written yet, in runs of `run` scalars of one
 * seed writer, a clock left unused between runs so no two runs join: a run of 1 makes every
 * character its own leaf, as one record a keystroke minted them before clock ids, and a run past
 * the field's size is a document its writer typed in order.
 */
export const seed = mutation({
  args: { field: v.string(), chars: v.number(), run: v.number() },
  returns: v.object({ count: v.number(), pages: v.number() }),
  handler: async (ctx, { field, chars, run }) => {
    const writes = new Writes(ctx.db);
    const doc = await writes.row(field);
    if (doc === null || doc.seq !== 0)
      throw new EmbeddedInvariantError("proto: a seed of a written field");
    const writer = Writer.replica("proto-seed", field);
    const runs: Run[] = [];
    let text = "";
    for (let at = 0; at < chars; at += run) {
      const start = (doc.count + at) % SAMPLE.length;
      const len = Math.min(run, chars - at);
      const piece = SAMPLE.repeat(Math.ceil(len / SAMPLE.length) + 1).slice(start, start + len);
      const at0 = doc.count + at;
      runs.push(new Run(new Scalar(writer, at0 + Math.floor(at0 / run)), piece));
      text += piece;
    }
    const tree = writes.tree(doc.field, doc.top, doc.count, doc.head);
    await tree.replace(doc.count, doc.count, runs);
    const patch = await writes.pages(doc, tree);
    const whole = ((await new Copy(ctx.db, field).text(0)) ?? "") + text;
    for (const part of await ctx.db
      .query("protoBases")
      .withIndex("by_field_and_seq_and_part", (q) => q.eq("field", field).eq("seq", 0))
      .collect())
      await ctx.db.delete(part._id);
    await new Spans(ctx.db, field).base(0, 0, whole);
    await ctx.db.patch(doc._id, { ...patch, initial: tree.count });
    return { count: tree.count, pages: patch.pages ?? 0 };
  },
});

/** `B` for one record queued for the sequencer (`based`). */
export const ahead = query({
  args: { field: v.string(), writer: v.bytes(), base: v.number(), pending: v.array(v.number()) },
  returns: v.object({ text: v.string(), digest: v.string(), needs: v.number() }),
  handler: async (ctx, { field, writer, base, pending }) =>
    await based(ctx.db, field, writer, base, pending, new Map()),
});

/**
 * The `B` of every record of one device batch, in order, in one call: each as `ahead` answers it
 * once the records before it in the batch have merged as they were authored, which is exactly the
 * record row each one's push writes when it merges. A later record's `B` holds only while every
 * record before it merged; past one that did not, its push reads `ahead` again.
 */
export const aheads = query({
  args: {
    writer: v.bytes(),
    records: v.array(
      v.object({
        field: v.string(),
        base: v.number(),
        pending: v.array(v.number()),
        record: v.bytes(),
      }),
    ),
  },
  returns: v.array(v.object({ text: v.string(), digest: v.string(), needs: v.number() })),
  handler: async (ctx, { writer, records }) => {
    const batch = new Map<number, Pending & { field: string }>();
    const out: { text: string; digest: string; needs: number }[] = [];
    for (const { field, base, pending, record: encoded } of records) {
      const read = await based(ctx.db, field, writer, base, pending, batch);
      out.push(read);
      const record = Record.decode(bytes(encoded));
      batch.set(record.counter, {
        field,
        merged: true,
        base: record.base,
        clock: record.clock,
        changes: record.changes,
        removed: Diff.removed(read.text, record.changes),
      });
    }
    return out;
  },
});

/**
 * `B` for a record queued for the sequencer: canonical(base) from the immutable copy, and the
 * writer's `pending` records (its merged records canonical(base) lacks, by counter) on top, so the
 * read conflicts with no other push and with no sequencer batch. A pending record of the same
 * batch is taken from `batch` as it will merge, not read.
 */
async function based(
  db: QueryCtx["db"],
  field: string,
  writer: ArrayBuffer,
  base: number,
  pending: readonly number[],
  batch: ReadonlyMap<number, Pending & { field: string }>,
): Promise<{ text: string; digest: string; needs: number }> {
  const text = await new Copy(db, field).text(base);
  if (text === undefined) throw new EmbeddedInvariantError("proto: a base below the copy's oldest");
  const hex = new Writer(bytes(writer)).hex;
  const records: Pending[] = [];
  for (const counter of pending) {
    const held = batch.get(counter);
    if (held !== undefined) {
      if (held.field === field) records.push(held);
      continue;
    }
    const record = await db
      .query("protoRecords")
      .withIndex("by_hex_and_counter", (q) => q.eq("hex", hex).eq("counter", counter))
      .unique();
    if (record !== null && record.field === field && record.merged)
      records.push({
        merged: true,
        base: record.base,
        clock: record.clock,
        changes: Record.parse(bytes(record.changes)),
        removed: record.removed,
      });
  }
  if (records.length === 0) return { text, digest: handoff(text, base), needs: base };
  const from = Math.min(...records.map((record) => record.base));
  const rows = new Rows(db, field, base);
  const floor = Push.floor(bytes(writer), from, await rows.since(from));
  let length: number | undefined;
  if (floor - 1 === base) length = scalars(text);
  else if (floor - 1 === 0) length = scalars((await new Copy(db, field).text(0)) ?? "");
  else length = (await rows.at(floor - 1))?.length;
  if (length === undefined) throw new EmbeddedInvariantError("proto: a branch below the log");
  const logged = await rows.since(floor - 1);
  const ahead = Push.ahead(bytes(writer), base, text, { length, logged, floor }, records);
  // The sequencer places this record on its writer's branch from the oldest of these bases: the
  // log must keep it until then.
  const needs = Math.min(base, floor - 1);
  return { text: ahead, digest: handoff(ahead, needs), needs };
}

/**
 * The push of a queued record (the spike): admission as `commit`'s, the handler's write compiled
 * against the `B` `ahead` handed over, and the record queued for the sequencer. It writes only
 * the replica's own rows and reads nothing another replica's push or a sequencer batch writes, so
 * pushes do not conflict; its outcome is decided here, and its seq when the sequencer places it.
 */
export const enqueue = mutation({
  args: {
    field: v.string(),
    writer: v.bytes(),
    record: v.bytes(),
    base: v.string(),
    digest: v.string(),
    written: v.string(),
    acked: v.number(),
    needs: v.number(),
  },
  returns: v.object({ outcome: v.string(), seq: v.number(), readyThrough: v.number() }),
  handler: async (ctx, args) => {
    const writer = bytes(args.writer);
    const hex = new Writer(writer).hex;
    const record = Record.decode(bytes(args.record));
    const replicas = await Replicas.open(ctx.db, hex, args.field, args.record, args.acked);
    const answered = replicas.answer(record);
    if (answered !== undefined) return answered;
    if (handoff(args.base, args.needs) !== args.digest)
      throw new EmbeddedInvariantError("proto: an enqueue's base is not the one ahead handed over");
    const compiled = Push.compile(record, args.base, args.written);
    let outcome = "none";
    if (compiled !== undefined) {
      outcome = compiled.merged ? "merge" : "head";
      const queued = await ctx.db.insert("protoRecords", {
        field: args.field,
        writer: args.writer,
        hex,
        counter: record.counter,
        base: record.base,
        clock: record.clock,
        merged: compiled.merged,
        changes: buffer(Record.changes(compiled.changes)),
        removed: compiled.removed,
      });
      await ctx.db.insert("protoQueue", { field: args.field, record: queued, needs: args.needs });
      await ctx.scheduler.runAfter(0, internal.proto.wake, {});
    }
    return await replicas.settle(record, outcome, -1);
  },
});

/**
 * Settle a record whose handler threw: its counter is spent and its receipt answers `outcome`, as
 * a run that refused it, so its replica's later records are admitted in order. Nothing is queued.
 */
export const refuse = mutation({
  args: {
    field: v.string(),
    writer: v.bytes(),
    record: v.bytes(),
    acked: v.number(),
    outcome: v.string(),
  },
  returns: v.object({ outcome: v.string(), seq: v.number(), readyThrough: v.number() }),
  handler: async (ctx, args) => {
    const record = Record.decode(bytes(args.record));
    const replicas = await Replicas.open(
      ctx.db,
      new Writer(bytes(args.writer)).hex,
      args.field,
      args.record,
      args.acked,
    );
    return replicas.answer(record) ?? (await replicas.settle(record, args.outcome, -1));
  },
});

/**
 * A push's wake: start the sequencer driver unless it runs. A wake that finds it running writes
 * nothing, so it conflicts with nothing; the driver reads every queue before it stops, so a record
 * queued while it ran is placed by it.
 */
export const wake = internalMutation({
  args: {},
  returns: v.null(),
  handler: async (ctx) => {
    const driver = await ctx.db.query("protoSequencers").first();
    if (driver === null) return null;
    if (driver.running) {
      // A driver whose job is gone (it failed, or was canceled) runs nothing: start another.
      const job = driver.job === undefined ? null : await ctx.db.system.get(driver.job);
      if (job === null || job.state.kind === "pending" || job.state.kind === "inProgress")
        return null;
    }
    const term = driver.term + 1;
    const job = await ctx.scheduler.runAfter(0, internal.proto.drive, { term });
    await ctx.db.patch(driver._id, { running: true, job, term });
    return null;
  },
});

/** Batches one `drive` starts before it hands over to a fresh one, within an action's life. */
const DRIVE = 2000;

type Listing = { field: string; ids: Id<"protoQueue">[] }[];

/**
 * The sequencer driver: one action for every field's chain, so its cost follows how long anything
 * is being typed, not how many fields are (finding 37). Each field's chain is one batch after
 * another, each its own transaction; different fields' batches touch disjoint rows and run at once.
 * A list of every queue, read in a query (a snapshot, conflicting with nothing), names each batch's
 * records, which the batch reads by id: a record a push commits after the list joins a later batch,
 * so no wait decides which. Whenever a batch ends the queues are listed again, past the records
 * still being placed, and every field with records and no batch running starts one; that list is
 * also the next one for the fields still running, which take it as it is when it is full (a
 * backlog) and read again otherwise, so records pushed during a batch join the next one. Once no
 * batch runs and the list is empty, the driver stops and lists once more: a record a push queued
 * before the stop is in that list, and the driver resumes unless a wake already started another;
 * one queued after it wakes a fresh driver. No chain mutation reads a queue's range, so none meets
 * a push. An action drives it rather than mutations rescheduling themselves: a
 * scheduled mutation due a few milliseconds ahead can leave the scheduler idle for five seconds
 * (finding 30), and a batch's optimistic concurrency retries run in the action's own call.
 */
export const drive = internalAction({
  args: { term: v.number() },
  returns: v.null(),
  handler: async (ctx, { term }) => {
    const limits = new Map<string, number>();
    const running = new Map<string, Promise<void>>();
    const placing = new Map<string, Id<"protoQueue">[]>();
    /** Fields whose batch failed: the list read while it ran lacks its records, so it lists again. */
    const failed = new Set<string>();
    let started = 0;
    const start = (field: string, ids: Id<"protoQueue">[]) => {
      const limit = limits.get(field) ?? BATCH;
      const batch = ids.slice(0, limit);
      started++;
      failed.delete(field);
      placing.set(field, batch);
      running.set(
        field,
        ctx.runMutation(internal.proto.sequence, { field, ids: batch }).then(
          () => {
            limits.set(field, Math.min(BATCH, limit * 2));
            running.delete(field);
            placing.delete(field);
          },
          (error: unknown) => {
            // A batch that failed placed nothing: it lost its optimistic concurrency retries, or
            // ran past Convex's time limit. Its field runs again half as large, so a batch that
            // cannot fit shrinks to one record, and no other field waits on it. Dying here would
            // leave the driver marked running with nothing driving it.
            console.error(
              `proto: a sequencer batch of ${field} failed; running a smaller one`,
              error,
            );
            limits.set(field, Math.max(1, Math.floor(limit / 2)));
            failed.add(field);
            running.delete(field);
            placing.delete(field);
          },
        ),
      );
    };
    const list = async (): Promise<Listing> => {
      try {
        return await ctx.runQuery(internal.proto.queued, {
          limit: BATCH,
          after: [...placing.values()].flat(),
        });
      } catch (error) {
        console.error("proto: listing the queues failed", error);
        return [];
      }
    };
    let known: Listing = [];
    while (started < DRIVE) {
      if (running.size > 0) {
        await Promise.race(running.values());
        // A field whose list was full when its batch began takes it as it is.
        for (const { field, ids } of known)
          if (
            !running.has(field) &&
            !failed.has(field) &&
            ids.length >= (limits.get(field) ?? BATCH)
          )
            start(field, ids);
      }
      known = await list();
      for (const { field, ids } of known)
        if (!running.has(field) && ids.length > 0) start(field, ids);
      if (running.size > 0) continue;
      try {
        await ctx.runMutation(internal.proto.stop, { term });
        // A record queued before the stop is in this list; one queued after it wakes a driver. A
        // list that failed may have missed one, so the driver resumes.
        const left = await ctx
          .runQuery(internal.proto.queued, { limit: 1, after: [] })
          .catch(() => undefined);
        if (left?.length === 0) return null;
        if (!(await ctx.runMutation(internal.proto.resume, { term }))) return null;
        known = [];
      } catch (error) {
        console.error("proto: stopping the driver failed", error);
      }
    }
    await Promise.all(running.values());
    await ctx.runMutation(internal.proto.relay, { term });
    return null;
  },
});

/** Hand the driver's term to a fresh `drive`, recording its job so a wake can tell it lives. */
export const relay = internalMutation({
  args: { term: v.number() },
  returns: v.null(),
  handler: async (ctx, { term }) => {
    const driver = await ctx.db.query("protoSequencers").first();
    if (driver === null || driver.term !== term) return null;
    const job = await ctx.scheduler.runAfter(0, internal.proto.drive, { term });
    await ctx.db.patch(driver._id, { job });
    return null;
  },
});

/** Queue documents one listing reads at most, so a long backlog never fills a query. */
const LISTED = 1024;

/**
 * Every field's oldest `limit` queued records, in arrival order, but those of the batches `after`
 * (placed, or being placed as this reads): the next batch of each.
 */
export const queued = internalQuery({
  args: { limit: v.number(), after: v.array(v.id("protoQueue")) },
  returns: v.array(v.object({ field: v.string(), ids: v.array(v.id("protoQueue")) })),
  handler: async (ctx, { limit, after }) => {
    const placing = new Set<string>(after);
    const fields = new Map<string, Id<"protoQueue">[]>();
    let read = 0;
    for await (const entry of ctx.db.query("protoQueue")) {
      if (++read > LISTED) break;
      if (placing.has(entry._id)) continue;
      const ids = fields.get(entry.field) ?? [];
      fields.set(entry.field, ids);
      if (ids.length < limit) ids.push(entry._id);
    }
    return [...fields].map(([field, ids]) => ({ field, ids }));
  },
});

/** Mark the driver of `term` stopped, so the next push's wake starts another. */
export const stop = internalMutation({
  args: { term: v.number() },
  returns: v.null(),
  handler: async (ctx, { term }) => {
    const driver = await ctx.db.query("protoSequencers").first();
    if (driver !== null && driver.term === term) await ctx.db.patch(driver._id, { running: false });
    return null;
  },
});

/**
 * Mark the stopped driver of `term` running again, for records queued before its stop; answers
 * false when a wake has started another term meanwhile, which places them instead.
 */
export const resume = internalMutation({
  args: { term: v.number() },
  returns: v.boolean(),
  handler: async (ctx, { term }) => {
    const driver = await ctx.db.query("protoSequencers").first();
    if (driver === null || driver.term !== term || driver.running) return false;
    await ctx.db.patch(driver._id, { running: true });
    return true;
  },
});

/** One batch of a field's sequencer chain, for its `drive` action (`place`). */
export const sequence = internalMutation({
  args: { field: v.string(), ids: v.array(v.id("protoQueue")) },
  returns: v.null(),
  handler: async (ctx, { field, ids }) => {
    await place(ctx, field, ids);
    return null;
  },
});

/**
 * One batch of a field's sequencer chain: place the queued records `ids` at the head, in arrival
 * order, each merged on its writer's branch, one tree, then the pages, one log page, the copy's
 * span and the field row written once for the batch. It reads the queue only by those ids, so it
 * meets no push. A record an earlier attempt already placed has left the queue and is skipped.
 */
/**
 * Places queued records at a field's head one after another, each merged on its writer's branch,
 * in a tree it holds in memory: what a batch writes, and what a preview answers without writing
 * (finding 67).
 */
class Sequencer {
  readonly rows: Rows;
  seq: number;
  last: Field["last"];
  prior: number;
  clock: number;
  delta = new Delta();

  constructor(
    db: QueryCtx["db"],
    private readonly doc: Field,
    readonly tree: Tree,
  ) {
    this.rows = new Rows(db, doc.field, doc.seq);
    ({ seq: this.seq, last: this.last, prior: this.prior, clock: this.clock } = doc);
  }

  /** Place `record` at the head: its canonical entry, appended to the rows read after it. */
  async place(record: Doc<"protoRecords">): Promise<Logged> {
    const { doc, rows } = this;
    const writer = bytes(record.writer);
    const last = this.last;
    const foreign = last === undefined ? 0 : last.writer === record.hex ? this.prior : last.seq;
    let branch: Branch | undefined;
    if (foreign > record.base) {
      const past = await rows.since(record.base);
      const floor = Push.floor(writer, record.base, past);
      if (floor - 1 < doc.floor)
        throw new EmbeddedInvariantError("proto: a queued record's branch below the log");
      const before = await rows.at(floor - 1);
      const length = before?.length ?? (floor - 1 === 0 ? doc.initial : undefined);
      if (length === undefined) throw new EmbeddedInvariantError("proto: a branch's length");
      branch = { length, logged: await rows.since(floor - 1), floor };
    }
    const committed = await new Push(this.tree, this.seq, writer, branch, this.clock).sequence(
      record.counter,
      record.base,
      record.clock,
      {
        merged: record.merged,
        changes: Record.parse(bytes(record.changes)),
        removed: record.removed,
      },
    );
    const { logged } = committed;
    rows.append(logged);
    const author = new Writer(logged.writer).hex;
    this.prior = last === undefined || last.writer === author ? this.prior : last.seq;
    this.last = { writer: author, seq: logged.seq };
    this.seq = logged.seq;
    this.clock += committed.minted;
    this.delta = this.delta.compose(committed.delta);
    return logged;
  }
}

async function place(
  ctx: MutationCtx,
  field: string,
  ids: readonly Id<"protoQueue">[],
): Promise<void> {
  const waiting = (await Promise.all(ids.map((id) => ctx.db.get(id)))).filter(
    (entry): entry is Doc<"protoQueue"> => entry !== null,
  );
  if (waiting.length === 0) return;
  const writes = new Writes(ctx.db);
  const doc = await writes.row(field);
  if (doc === null || doc.spans === undefined)
    throw new EmbeddedInvariantError("proto: a queue for no field");
  const tree = writes.tree(doc.field, doc.top, doc.count, doc.head);
  const sequencer = new Sequencer(ctx.db, doc, tree);
  const appended: Row[] = [];
  const records = await Promise.all(waiting.map((entry) => ctx.db.get(entry.record)));
  for (const [at, entry] of waiting.entries()) {
    const record = records[at];
    if (record === undefined || record === null)
      throw new EmbeddedInvariantError("proto: a queued record");
    const logged = await sequencer.place(record);
    appended.push({
      seq: logged.seq,
      base: logged.base,
      writer: buffer(logged.writer),
      counter: logged.counter,
      ...(logged.changes === undefined ? {} : { changes: buffer(logged.changes) }),
      ...(logged.removed === undefined ? {} : { removed: logged.removed }),
      entry: buffer(logged.entry),
      erased: logged.erased,
      length: logged.length,
    });
    await ctx.db.delete(entry._id);
  }
  const { seq, last, prior, clock, delta } = sequencer;
  await ctx.db.insert("protoLogPages", { field, first: doc.seq + 1, last: seq, rows: appended });
  const pages = await writes.pages(doc, tree);
  const spans = new Spans(ctx.db, field);
  const state = doc.spans;
  const weight = state.weight + (await spans.append(state.batches, doc.seq, seq, delta));
  let bases = state.bases;
  if (weight >= Math.max(tree.count, REBASE)) {
    const text = await spans.text(seq);
    if (text === undefined) throw new EmbeddedInvariantError("proto: the head's text");
    await spans.base(seq, state.batches + 1, text);
    bases = [...bases, { seq, batch: state.batches + 1 }].slice(-2);
  }
  const oldest = bases[0] ?? { seq: 0, batch: 0 };
  await spans.sweep(oldest.batch, oldest.seq);
  // No queued record's branch may start below the log: the floor stops at the oldest base any
  // still needs (its own, or its writer's pending records' its push read). Only a floor that
  // would move asks, and only below where it would move to, so the read meets no push but one
  // standing that far behind.
  let floor = Math.max(doc.floor, Math.min(oldest.seq, doc.pinned ?? Infinity));
  if (floor > doc.floor) {
    const needed = await ctx.db
      .query("protoQueue")
      .withIndex("by_field_and_needs", (q) => q.eq("field", field).lt("needs", floor))
      .first();
    if (needed !== null) floor = Math.max(doc.floor, needed.needs);
  }
  const log = await writes.drop(doc, floor, PAY);
  await ctx.db.patch(doc._id, {
    ...pages,
    ...log,
    seq,
    last,
    prior,
    clock,
    spans: {
      batches: state.batches + 1,
      weight: bases === state.bases ? weight : 0,
      bases,
    },
  });
}

/** The canonical entries past `after`, at most `limit` of them: one answer page of the feed. */
export const feed = query({
  args: { field: v.string(), after: v.number(), limit: v.number() },
  returns: v.object({ entries: v.array(v.bytes()), seq: v.number() }),
  handler: async (ctx, { field, after, limit }) => {
    const rows = await new Log(ctx.db, field).after(after, limit);
    return { entries: rows.map((row) => row.entry), seq: rows.at(-1)?.seq ?? after };
  },
});

/** Queued records a preview places provisionally, at most. */
const PREVIEW = 64;

/**
 * The feed (`feed`), and once it reaches the head, the field's queued records placed after it as
 * the sequencer will place them, in queue order, nothing written: provisional entries a device
 * renders until the sequenced ones confirm them (finding 67). A record's outcome is decided at its
 * push, so a queued record's content is final; only its place can still move, when the sequencer
 * takes records in another order than the queue listed them.
 */
export const preview = query({
  args: { field: v.string(), after: v.number(), limit: v.number() },
  returns: v.object({
    entries: v.array(v.bytes()),
    seq: v.number(),
    provisional: v.array(v.object({ entry: v.bytes(), writer: v.bytes(), counter: v.number() })),
  }),
  handler: async (ctx, { field, after, limit }) => {
    const rows = await new Log(ctx.db, field).after(after, limit);
    const seq = rows.at(-1)?.seq ?? after;
    const entries = rows.map((row) => row.entry);
    const fields = new Fields(ctx.db);
    const doc = await fields.row(field);
    if (doc === null || seq < doc.seq) return { entries, seq, provisional: [] };
    const queued = await ctx.db
      .query("protoQueue")
      .withIndex("by_field", (q) => q.eq("field", field))
      .take(PREVIEW);
    const sequencer = new Sequencer(
      ctx.db,
      doc,
      fields.tree(doc.field, doc.top, doc.count, doc.head),
    );
    const provisional: { entry: ArrayBuffer; writer: ArrayBuffer; counter: number }[] = [];
    for (const record of await Promise.all(queued.map((entry) => ctx.db.get(entry.record)))) {
      if (record === null) continue;
      // A record this read cannot place (its branch already below the log) ends the preview there:
      // the batch that places it decides, and the feed carries the outcome.
      const logged = await sequencer.place(record).catch(() => undefined);
      if (logged === undefined) break;
      provisional.push({
        entry: buffer(logged.entry),
        writer: record.writer,
        counter: record.counter,
      });
    }
    return { entries, seq, provisional };
  },
});

/**
 * Open a snapshot (§3.4): pin the head's tree under a hold, so collection keeps its pages and the
 * log from its seq, until the device closes it. Answers the hold, its seq, its root, and which of
 * the opener's `pending` records it holds.
 */
export const open = mutation({
  args: { field: v.string(), writer: v.bytes(), pending: v.array(v.number()) },
  returns: v.object({
    hold: v.string(),
    seq: v.number(),
    root: v.bytes(),
    count: v.number(),
    held: v.array(v.number()),
  }),
  handler: async (ctx, { field, writer, pending }) => {
    const doc = await new Fields(ctx.db).row(field);
    if (doc === null) throw new EmbeddedInvariantError("proto: a snapshot of no field");
    const hold = await ctx.db.insert("protoHolds", {
      field,
      seq: doc.seq,
      ...(doc.top === undefined ? {} : { top: doc.top }),
      ...(doc.head === undefined ? {} : { head: doc.head }),
      count: doc.count,
    });
    await ctx.db.patch(doc._id, {
      holds: doc.holds + 1,
      pinned: Math.min(doc.pinned ?? doc.seq, doc.seq),
    });
    const top = doc.top === undefined ? undefined : { id: bytes(doc.top.id), level: doc.top.level };
    // A merged record that has left the queue was placed by a batch this transaction reads past,
    // so the snapshot holds it; every other one the device holds pending is authored again on it
    // (§2.7). The device's pushes run in order before this, so each of `pending` has been pushed.
    const hex = new Writer(bytes(writer)).hex;
    const held: number[] = [];
    for (const counter of pending) {
      const record = await ctx.db
        .query("protoRecords")
        .withIndex("by_hex_and_counter", (q) => q.eq("hex", hex).eq("counter", counter))
        .unique();
      if (record === null || record.field !== field || !record.merged) continue;
      const queued = await ctx.db
        .query("protoQueue")
        .withIndex("by_record", (q) => q.eq("record", record._id))
        .first();
      if (queued === null) held.push(counter);
    }
    return { hold, seq: doc.seq, root: buffer(Digest.root(top)), count: doc.count, held };
  },
});

/** One answer page of a held snapshot: the leaf pages from scalar `after`, and where to go on. */
export const read = query({
  args: { hold: v.string(), after: v.number() },
  returns: v.object({ pages: v.array(v.bytes()), next: v.number(), done: v.boolean() }),
  handler: async (ctx, args) => {
    const id = ctx.db.normalizeId("protoHolds", args.hold);
    const hold = id === null ? null : await ctx.db.get(id);
    if (hold === null) throw new EmbeddedInvariantError("proto: a snapshot read after its close");
    const tree = new Fields(ctx.db).tree(hold.field, hold.top, hold.count, hold.head);
    const pages = await tree.pages(args.after, SNAPSHOT_PAGES, SNAPSHOT_BYTES);
    const next = args.after + pages.reduce((sum, page) => sum + page.count, 0);
    return {
      pages: pages.map((page) => buffer(page.encode())),
      next,
      done: next >= hold.count,
    };
  },
});

/** Close a snapshot: its pages are no longer pinned, and collection drains what it held back. */
export const close = mutation({
  args: { hold: v.string() },
  returns: v.null(),
  handler: async (ctx, args) => {
    const id = ctx.db.normalizeId("protoHolds", args.hold);
    const hold = id === null ? null : await ctx.db.get(id);
    if (hold === null) return null;
    await ctx.db.delete(hold._id);
    const doc = await new Fields(ctx.db).row(hold.field);
    if (doc === null) return null;
    const holds = doc.holds - 1;
    await ctx.db.patch(doc._id, { holds, pinned: holds === 0 ? undefined : doc.pinned });
    if (holds === 0) await ctx.scheduler.runAfter(0, internal.proto.collect, { field: hold.field });
    return null;
  },
});

/** Collect the garbage a closed snapshot held back, a bounded step at a time. */
export const collect = internalMutation({
  args: { field: v.string() },
  returns: v.null(),
  handler: async (ctx, { field }) => {
    const doc = await new Fields(ctx.db).row(field);
    if (doc === null || doc.holds > 0) return null;
    if (await new Writes(ctx.db).collect(field))
      await ctx.scheduler.runAfter(0, internal.proto.collect, { field });
    return null;
  },
});

/** A row of the platform-floor workload: one write, as small as a write is. */
export const floorWrite = mutation({
  args: { n: v.number() },
  returns: v.null(),
  handler: async (ctx, { n }) => {
    await ctx.db.insert("protoFloor", { n });
    return null;
  },
});

/** The newest row of the platform-floor workload, which its watch sees each write through. */
export const floorLatest = query({
  args: {},
  returns: v.union(v.null(), v.number()),
  handler: async (ctx) => (await ctx.db.query("protoFloor").order("desc").first())?.n ?? null,
});

/** The field's counts: its pages live, written and reused, and its text copy's shape. */
export const stats = query({
  args: { field: v.string() },
  returns: v.union(
    v.null(),
    v.object({
      seq: v.number(),
      count: v.number(),
      level: v.union(v.null(), v.number()),
      pages: v.number(),
      written: v.number(),
      reused: v.number(),
      stored: v.number(),
      floor: v.number(),
      dropped: v.number(),
      root: v.bytes(),
    }),
  ),
  handler: async (ctx, { field }) => {
    const doc = await new Fields(ctx.db).row(field);
    if (doc === null) return null;
    return {
      seq: doc.seq,
      count: doc.count,
      level: doc.top?.level ?? null,
      pages: doc.pages,
      written: doc.written,
      reused: doc.reused,
      stored: doc.stored,
      floor: doc.floor,
      dropped: doc.dropped,
      root: buffer(
        Digest.root(
          doc.top === undefined ? undefined : { id: bytes(doc.top.id), level: doc.top.level },
        ),
      ),
    };
  },
});

// Convex keeps this module's evaluated context for the next call it serves; the module keeps no
// state.
export const experimental_reuseContext = true;
