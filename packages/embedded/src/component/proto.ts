import { v } from "convex/values";

import { EmbeddedInvariantError } from "../lib/error";
import { sha256Bytes } from "../lib/sha";
import { getWallTime, wait as delay } from "../lib/time";
import { Delta, scalars } from "../sequence/proto/delta";
import { Scalar, Writer } from "../sequence/proto/id";
import { Entry, Record } from "../sequence/proto/op";
import { Page, Tree } from "../sequence/proto/pages";
import { type Branch, Handoff, type Logged, type Pending, Push } from "../sequence/proto/push";
import { Digest, Run } from "../sequence/proto/visible";
import { internal } from "./_generated/api";
import type { Doc, Id } from "./_generated/dataModel";
import {
  internalAction,
  internalMutation,
  type MutationCtx,
  mutation,
  query,
  type QueryCtx,
} from "./server";

// Protocol v19's prototype push, feed and snapshot for text fields (`sequence/proto`). A record's
// handler runs in the application, between `prepare`, which answers the base `B` it reads, and
// `commit`, which compiles its write against that same `B` and merges or answers Head (model A).
// The two calls run in the handler's one transaction, so nothing moves the head between them:
// `prepare` hands `B` over with the head's seq and `B`'s digest, and `commit` checks both and
// renders nothing again (finding 3).

const buffer = (bytes: Uint8Array): ArrayBuffer => bytes.slice().buffer;
const bytes = (value: ArrayBuffer): Uint8Array => new Uint8Array(value);

/** A level of the text copy holds `FANOUT^(level+1)` pushes before it composes into the next. */
const FANOUT = 16;
/** The copy's base is rewritten once its deltas weigh as much as it does, and this at least. */
const REBASE = 4096;
/** UTF-16 units of the copy's base a document holds. */
const PART = 1 << 18;

type Field = Doc<"protoFields">;

function equal(a: Uint8Array, b: Uint8Array): boolean {
  return a.length === b.length && a.every((byte, at) => byte === b[at]);
}

/** The digest `commit` checks `B` and the branch `prepare` handed over against. */
function handoff(text: string, branch: Uint8Array | undefined): string {
  const utf8 = new TextEncoder().encode(text);
  const all = new Uint8Array(utf8.length + (branch?.length ?? 0));
  all.set(utf8);
  if (branch !== undefined) all.set(branch, utf8.length);
  return sha256Bytes(all);
}

/** Log rows a push drops below the floor: more than it appends, so the dead log drains. */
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

  /** The head's text: the copy's base, then its levels oldest first, then its newest delta. */
  async text(doc: Field): Promise<string> {
    const parts = await this.db
      .query("protoText")
      .withIndex("by_field_and_part", (q) => q.eq("field", doc.field))
      .collect();
    const levels = await this.db
      .query("protoDeltas")
      .withIndex("by_field_and_level", (q) => q.eq("field", doc.field))
      .order("desc")
      .collect();
    let text = parts.map((part) => part.text).join("");
    for (const level of levels) text = Delta.decode(bytes(level.delta)).apply(text);
    return Delta.decode(bytes(doc.delta)).apply(text);
  }

  /**
   * The log a push by `writer` on `base` reads: none when no other writer's entry stands past
   * `base`, else the entries past the oldest base its writer still has in play.
   */
  async branch(doc: Field, writer: Uint8Array, base: number): Promise<Branch | undefined> {
    const hex = new Writer(writer).hex;
    const foreign = doc.last === undefined ? 0 : doc.last.writer === hex ? doc.prior : doc.last.seq;
    if (foreign <= base) return undefined;
    const field = doc.field;
    const past = (
      await this.db
        .query("protoLog")
        .withIndex("by_field_and_seq", (q) => q.eq("field", field).gt("seq", base))
        .collect()
    ).map((row) => Fields.logged(row));
    const floor = Push.floor(writer, base, past);
    // A base whose log is collected cannot be rendered: the handler reads the head (§4.4 row 9).
    if (floor - 1 < doc.floor) return undefined;
    const first = past[0];
    if (floor === base + 1 && first !== undefined && first.seq === floor)
      return { length: first.length - Push.grows(first), logged: past, floor };
    const below = (
      await this.db
        .query("protoLog")
        .withIndex("by_field_and_seq", (q) =>
          q
            .eq("field", field)
            .gte("seq", floor - 1)
            .lte("seq", base),
        )
        .collect()
    ).map((row) => Fields.logged(row));
    const length =
      below[0]?.seq === floor - 1 ? below[0].length : floor - 1 === 0 ? doc.initial : 0;
    return { length, logged: [...below.filter((entry) => entry.seq >= floor), ...past], floor };
  }

  static logged(row: Doc<"protoLog">): Logged {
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

  /**
   * Take a checkpoint once the log since the last weighs as much as the text, keep the log from
   * the second-newest checkpoint and no held seq, and drop at most `PAY` rows below that floor.
   */
  async log(doc: Field, seq: number, appended: number): Promise<Partial<Field>> {
    let since = doc.since + appended;
    let checkpoints = doc.checkpoints;
    if (since >= Math.max(doc.base, REBASE)) {
      checkpoints = [...checkpoints, seq].slice(-2);
      since = 0;
    }
    const floor = Math.max(
      doc.floor,
      Math.min(checkpoints.length === 2 ? (checkpoints[0] ?? 0) : 0, doc.pinned ?? Infinity),
    );
    return { since, checkpoints, ...(await this.drop(doc, floor, PAY)) };
  }

  /** Raise the log's floor to `floor` and drop at most `limit` rows below it. */
  async drop(doc: Field, floor: number, limit: number): Promise<Partial<Field>> {
    const dead = await this.db
      .query("protoLog")
      .withIndex("by_field_and_seq", (q) => q.eq("field", doc.field).lt("seq", floor))
      .take(limit);
    for (const row of dead) await this.db.delete(row._id);
    return { floor, dropped: doc.dropped + dead.length };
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

  /**
   * Compose `delta` into the copy's newest level, carry each full level into the next, and
   * rewrite the base once the levels weigh as much as it does: a push writes its change, and a
   * read of the head's text reads the base and one document a level.
   */
  async copy(doc: Field, delta: Delta): Promise<Partial<Field>> {
    const levels = doc.levels.map((level) => ({ ...level }));
    let newest = Delta.decode(bytes(doc.delta)).compose(delta);
    levels[0] = { pushes: (levels[0]?.pushes ?? 0) + 1, bytes: newest.encode().length };
    for (let at = 0; (levels[at]?.pushes ?? 0) >= FANOUT ** (at + 1); at++) {
      const lower = at === 0 ? newest : await this.#level(doc.field, at);
      const merged = (await this.#level(doc.field, at + 1)).compose(lower);
      await this.#store(doc.field, at + 1, merged);
      if (at === 0) newest = new Delta();
      else await this.#store(doc.field, at, new Delta());
      levels[at + 1] = {
        pushes: (levels[at + 1]?.pushes ?? 0) + (levels[at]?.pushes ?? 0),
        bytes: merged.encode().length,
      };
      levels[at] = { pushes: 0, bytes: 0 };
    }
    const delta0 = buffer(newest.encode());
    const weight = levels.reduce((sum, level) => sum + level.bytes, 0);
    if (weight < Math.max(doc.base, REBASE)) return { delta: delta0, levels };
    return await this.rebase(doc.field, await this.text({ ...doc, delta: delta0 }));
  }

  /** Rewrite the copy's base as `text` and clear its levels. */
  async rebase(field: string, text: string): Promise<Partial<Field>> {
    for (const part of await this.db
      .query("protoText")
      .withIndex("by_field_and_part", (q) => q.eq("field", field))
      .collect())
      await this.db.delete(part._id);
    for (const level of await this.db
      .query("protoDeltas")
      .withIndex("by_field_and_level", (q) => q.eq("field", field))
      .collect())
      await this.db.delete(level._id);
    let at = 0;
    for (let part = 0; at < text.length; part++) {
      let end = Math.min(at + PART, text.length);
      const code = text.charCodeAt(end - 1);
      if (end < text.length && code >= 0xd800 && code < 0xdc00) end--;
      await this.db.insert("protoText", { field, part, text: text.slice(at, end) });
      at = end;
    }
    return {
      delta: buffer(new Delta().encode()),
      levels: [],
      base: new TextEncoder().encode(text).length,
    };
  }

  async #level(field: string, level: number): Promise<Delta> {
    const row = await this.db
      .query("protoDeltas")
      .withIndex("by_field_and_level", (q) => q.eq("field", field).eq("level", level))
      .unique();
    return row === null ? new Delta() : Delta.decode(bytes(row.delta));
  }

  async #store(field: string, level: number, delta: Delta): Promise<void> {
    const row = await this.db
      .query("protoDeltas")
      .withIndex("by_field_and_level", (q) => q.eq("field", field).eq("level", level))
      .unique();
    const encoded = buffer(delta.encode());
    if (row === null) await this.db.insert("protoDeltas", { field, level, delta: encoded });
    else await this.db.patch(row._id, { delta: encoded });
  }
}

/** Spans of one level that compose into one of the next. */
const SPAN = 16;
/** Queued records one sequencer batch places at most. */
const BATCH = 64;
/**
 * How long before its run began a record must have been queued for the run to take it. A queued
 * record's `_creationTime` is its push's begin time, so a push still committing can queue below
 * a run's bound; past this age none is, and the run's read of the queue conflicts with no push.
 * It decides only which batch places a record, never its outcome.
 */
const SETTLE = 40;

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

  async #span(level: number, index: number): Promise<Doc<"protoSpans">> {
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
    const spans = await Promise.all(
      Copy.cover(base.batch, end).map(([level, index]) => this.#span(level, index)),
    );
    let delta = new Delta();
    for (const span of spans) delta = delta.compose(Delta.decode(bytes(span.delta)));
    if (holding.to !== seq)
      for (const row of await this.db
        .query("protoLog")
        .withIndex("by_field_and_seq", (q) =>
          q.eq("field", this.field).gt("seq", holding.from).lte("seq", seq),
        )
        .collect())
        for (const change of Push.changes(Entry.decode(bytes(row.entry)).ops))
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
   * Append batch `index`, from seq `from` to `to`, and compose every level it completes. Answers
   * the bytes of its level-0 span.
   */
  async append(index: number, from: number, to: number, delta: Delta): Promise<number> {
    const db = this.db;
    const encoded = delta.encode();
    await db.insert("protoSpans", {
      field: this.field,
      level: 0,
      index,
      from,
      to,
      delta: buffer(encoded),
    });
    for (let level = 1, size = SPAN; (index + 1) % size === 0; level++, size *= SPAN) {
      const lower = (index + 1) / (size / SPAN);
      const parts = await db
        .query("protoSpans")
        .withIndex("by_field_and_level_and_index", (q) =>
          q
            .eq("field", this.field)
            .eq("level", level - 1)
            .gte("index", lower - SPAN)
            .lt("index", lower),
        )
        .collect();
      let composed = new Delta();
      for (const part of parts) composed = composed.compose(Delta.decode(bytes(part.delta)));
      await db.insert("protoSpans", {
        field: this.field,
        level,
        index: (index + 1) / size - 1,
        from: parts[0]?.from ?? from,
        to,
        delta: buffer(composed.encode()),
      });
    }
    return encoded.length;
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
 * The log rows one sequencer batch reads, contiguous from the lowest seq a record's branch needed
 * through the head, with the rows the batch appends.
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
    const earlier = (
      await this.db
        .query("protoLog")
        .withIndex("by_field_and_seq", (q) =>
          q.eq("field", this.field).gte("seq", from).lt("seq", this.#start),
        )
        .collect()
    ).map((row) => Fields.logged(row));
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
      delta: buffer(new Delta().encode()),
      levels: [],
      base: 0,
      pages: 0,
      written: 0,
      reused: 0,
      stored: 0,
      dropped: 0,
      holds: 0,
      checkpoints: [],
      since: 0,
      floor: 0,
      clock: 0,
      spans: { batches: 0, weight: 0, bases: [{ seq: 0, batch: 0 }] },
    });
    await new Spans(ctx.db, field).base(0, 0, "");
    await ctx.db.insert("protoSequencers", { field, running: false });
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
    const whole = (await writes.text(doc)) + text;
    const copy = await writes.rebase(field, whole);
    for (const part of await ctx.db
      .query("protoBases")
      .withIndex("by_field_and_seq_and_part", (q) => q.eq("field", field).eq("seq", 0))
      .collect())
      await ctx.db.delete(part._id);
    await new Spans(ctx.db, field).base(0, 0, whole);
    await ctx.db.patch(doc._id, { ...patch, ...copy, initial: tree.count });
    return { count: tree.count, pages: patch.pages ?? 0 };
  },
});

/** `B`, the text a record's handler reads: canonical(base) and its writer's entries past it. */
export const prepare = query({
  args: { field: v.string(), writer: v.bytes(), base: v.number() },
  returns: v.object({
    text: v.string(),
    seq: v.number(),
    digest: v.string(),
    branch: v.optional(v.bytes()),
  }),
  handler: async (ctx, { field, writer, base }) => {
    const fields = new Fields(ctx.db);
    const doc = await fields.row(field);
    if (doc === null) return { text: "", seq: 0, digest: handoff("", undefined) };
    const head = await fields.text(doc);
    const branch = await fields.branch(doc, bytes(writer), base);
    const text = new Push(
      fields.tree(doc.field, doc.top, doc.count, doc.head),
      doc.seq,
      bytes(writer),
      branch,
    ).base(base, head);
    const handed = branch === undefined ? undefined : Handoff.encode(branch);
    return {
      text,
      seq: doc.seq,
      digest: handoff(text, handed),
      ...(handed === undefined ? {} : { branch: buffer(handed) }),
    };
  },
});

/**
 * Commit a record whose handler read `base` (as `prepare` handed it over, with the head's `seq`
 * and its `digest`) and wrote `written`. Receipts and admission are the replica's, across every
 * field it writes; the claim names the field (finding 8).
 */
export const commit = mutation({
  args: {
    field: v.string(),
    writer: v.bytes(),
    record: v.bytes(),
    base: v.string(),
    seq: v.number(),
    digest: v.string(),
    branch: v.optional(v.bytes()),
    written: v.string(),
    acked: v.number(),
  },
  returns: v.object({ outcome: v.string(), seq: v.number(), readyThrough: v.number() }),
  handler: async (ctx, args) => {
    const writer = bytes(args.writer);
    const hex = new Writer(writer).hex;
    const record = Record.decode(bytes(args.record));
    const replicas = await Replicas.open(ctx.db, hex, args.field, args.record, args.acked);
    const answered = replicas.answer(record);
    if (answered !== undefined) return answered;
    const writes = new Writes(ctx.db);
    const doc = await writes.row(args.field);
    if (doc === null) return { outcome: "missing", seq: 0, readyThrough: record.counter - 1 };
    const handed = args.branch === undefined ? undefined : bytes(args.branch);
    if (doc.seq !== args.seq || handoff(args.base, handed) !== args.digest)
      throw new EmbeddedInvariantError("proto: a commit's base is not the one prepare handed over");
    const tree = writes.tree(doc.field, doc.top, doc.count, doc.head);
    const branch = handed === undefined ? undefined : Handoff.decode(handed);
    const committed = await new Push(tree, doc.seq, writer, branch, doc.clock).commit(
      record,
      args.base,
      args.written,
    );
    let outcome = "none";
    let seq = doc.seq;
    if (committed !== undefined) {
      outcome = committed.merged ? "merge" : "head";
      const { logged } = committed;
      seq = logged.seq;
      const author = new Writer(logged.writer).hex;
      await ctx.db.insert("protoLog", {
        field: args.field,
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
      const pages = await writes.pages(doc, tree);
      const copy = await writes.copy(doc, committed.delta);
      const log = await writes.log(doc, seq, logged.entry.length + logged.erased.length);
      const last = doc.last;
      await ctx.db.patch(doc._id, {
        ...pages,
        ...copy,
        ...log,
        seq,
        last: { writer: author, seq },
        prior: last === undefined || last.writer === author ? doc.prior : last.seq,
        clock: doc.clock + committed.minted,
      });
    }
    return await replicas.settle(record, outcome, seq);
  },
});

/**
 * `B` for a record queued for the sequencer (the spike): canonical(base) from the immutable copy,
 * and the writer's `pending` records (its merged records canonical(base) lacks, by counter) on
 * top, so the read conflicts with no other push and with no sequencer batch.
 */
export const ahead = query({
  args: { field: v.string(), writer: v.bytes(), base: v.number(), pending: v.array(v.number()) },
  returns: v.object({ text: v.string(), digest: v.string() }),
  handler: async (ctx, { field, writer, base, pending }) => {
    const text = await new Copy(ctx.db, field).text(base);
    if (text === undefined)
      throw new EmbeddedInvariantError("proto: a base below the copy's oldest");
    const hex = new Writer(bytes(writer)).hex;
    const records: Pending[] = [];
    for (const counter of pending) {
      const record = await ctx.db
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
    if (records.length === 0) return { text, digest: handoff(text, undefined) };
    const from = Math.min(...records.map((record) => record.base));
    const rows = (
      await ctx.db
        .query("protoLog")
        .withIndex("by_field_and_seq", (q) => q.eq("field", field).gt("seq", from).lte("seq", base))
        .collect()
    ).map((row) => Fields.logged(row));
    const floor = Push.floor(bytes(writer), from, rows);
    const below =
      floor - 1 === base
        ? []
        : (
            await ctx.db
              .query("protoLog")
              .withIndex("by_field_and_seq", (q) =>
                q
                  .eq("field", field)
                  .gte("seq", floor - 1)
                  .lte("seq", from),
              )
              .collect()
          ).map((row) => Fields.logged(row));
    let length: number | undefined;
    if (floor - 1 === base) length = scalars(text);
    else if (below[0]?.seq === floor - 1) length = below[0].length;
    else if (floor - 1 === 0) length = scalars((await new Copy(ctx.db, field).text(0)) ?? "");
    if (length === undefined) throw new EmbeddedInvariantError("proto: a branch below the log");
    const logged = [...below.filter((row) => row.seq >= floor), ...rows];
    const ahead = Push.ahead(bytes(writer), base, text, { length, logged, floor }, records);
    return { text: ahead, digest: handoff(ahead, undefined) };
  },
});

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
  },
  returns: v.object({ outcome: v.string(), seq: v.number(), readyThrough: v.number() }),
  handler: async (ctx, args) => {
    const writer = bytes(args.writer);
    const hex = new Writer(writer).hex;
    const record = Record.decode(bytes(args.record));
    const replicas = await Replicas.open(ctx.db, hex, args.field, args.record, args.acked);
    const answered = replicas.answer(record);
    if (answered !== undefined) return answered;
    if (handoff(args.base, undefined) !== args.digest)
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
      await ctx.db.insert("protoQueue", { field: args.field, record: queued });
      await ctx.scheduler.runAfter(0, internal.proto.wake, { field: args.field });
    }
    return await replicas.settle(record, outcome, -1);
  },
});

/**
 * A push's wake: start the field's sequencer chain unless it runs. A wake that finds it running
 * writes nothing, so it conflicts with nothing; the chain reads the queue before it stops, so a
 * record queued while it ran is placed by it.
 */
export const wake = internalMutation({
  args: { field: v.string() },
  returns: v.null(),
  handler: async (ctx, { field }) => {
    const sequencer = await ctx.db
      .query("protoSequencers")
      .withIndex("by_field", (q) => q.eq("field", field))
      .unique();
    if (sequencer === null || sequencer.running) return null;
    await ctx.db.patch(sequencer._id, { running: true });
    await ctx.scheduler.runAfter(0, internal.proto.drive, { field });
    return null;
  },
});

/** Batches one `drive` runs before it hands the chain to a fresh one, within an action's life. */
const DRIVE = 2000;

/**
 * A field's sequencer chain: one batch after another, each its own transaction, waiting between
 * them for the oldest queued record to settle, until a batch finds the queue empty and stops the
 * chain. An action drives it rather than mutations rescheduling themselves: a scheduled mutation
 * due a few milliseconds ahead can leave the scheduler idle for five seconds (finding 30), and a
 * batch's optimistic concurrency retries run in the action's own call, not through the scheduler.
 */
export const drive = internalAction({
  args: { field: v.string() },
  returns: v.null(),
  handler: async (ctx, { field }) => {
    for (let at = 0; at < DRIVE; at++) {
      const wait: number | null = await ctx.runMutation(internal.proto.sequence, { field });
      if (wait === null) return null;
      if (wait > 0)
        await new Promise<void>((resolve) => {
          delay(wait, resolve);
        });
    }
    await ctx.scheduler.runAfter(0, internal.proto.drive, { field });
    return null;
  },
});

/**
 * One batch of a field's sequencer chain: place the records queued at least `SETTLE` before it
 * began at the head, in arrival order, each merged on its writer's branch as `commit` merges it,
 * one tree, one log append each, then the pages, the copy's span and the field row written once
 * for the batch. Answers how long the chain waits before its next batch, or `null` once it found
 * the queue empty and stopped the chain. A batch that finds nothing settled reads past its bound
 * once, to wait for the oldest record left or to stop; only that read reaches records still being
 * pushed, so the chain meets pushes only when it turns idle.
 */
export const sequence = internalMutation({
  args: { field: v.string() },
  returns: v.union(v.number(), v.null()),
  handler: async (ctx, { field }) => {
    const now = getWallTime();
    const waiting = await ctx.db
      .query("protoQueue")
      .withIndex("by_field", (q) => q.eq("field", field).lte("_creationTime", now - SETTLE))
      .take(BATCH);
    if (waiting.length === 0) {
      const next = await ctx.db
        .query("protoQueue")
        .withIndex("by_field", (q) => q.eq("field", field))
        .first();
      if (next !== null) return Math.max(1, next._creationTime + SETTLE - now);
      const sequencer = await ctx.db
        .query("protoSequencers")
        .withIndex("by_field", (q) => q.eq("field", field))
        .unique();
      if (sequencer !== null) await ctx.db.patch(sequencer._id, { running: false });
      return null;
    }
    const writes = new Writes(ctx.db);
    const doc = await writes.row(field);
    if (doc === null || doc.spans === undefined)
      throw new EmbeddedInvariantError("proto: a queue for no field");
    const tree = writes.tree(doc.field, doc.top, doc.count, doc.head);
    const rows = new Rows(ctx.db, field, doc.seq);
    let { seq, last, prior, clock } = doc;
    let delta = new Delta();
    let appended = 0;
    for (const entry of waiting) {
      const record = await ctx.db.get(entry.record);
      if (record === null) throw new EmbeddedInvariantError("proto: a queued record");
      const writer = bytes(record.writer);
      const foreign = last === undefined ? 0 : last.writer === record.hex ? prior : last.seq;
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
      const committed = await new Push(tree, seq, writer, branch, clock).sequence(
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
      await ctx.db.insert("protoLog", {
        field,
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
      rows.append(logged);
      const author = new Writer(logged.writer).hex;
      prior = last === undefined || last.writer === author ? prior : last.seq;
      last = { writer: author, seq: logged.seq };
      seq = logged.seq;
      clock += committed.minted;
      delta = delta.compose(committed.delta);
      appended += logged.entry.length + logged.erased.length;
      await ctx.db.delete(entry._id);
    }
    const wait = waiting.length === BATCH ? 0 : SETTLE;
    if (seq === doc.seq) return wait;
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
    const floor = Math.max(doc.floor, Math.min(oldest.seq, doc.pinned ?? Infinity));
    const log = await writes.drop(doc, floor, PAY * waiting.length);
    await ctx.db.patch(doc._id, {
      ...pages,
      ...log,
      seq,
      last,
      prior,
      clock,
      since: doc.since + appended,
      spans: {
        batches: state.batches + 1,
        weight: bases === state.bases ? weight : 0,
        bases,
      },
    });
    return wait;
  },
});

/** The canonical entries past `after`, at most `limit` of them: one answer page of the feed. */
export const feed = query({
  args: { field: v.string(), after: v.number(), limit: v.number() },
  returns: v.object({ entries: v.array(v.bytes()), seq: v.number() }),
  handler: async (ctx, { field, after, limit }) => {
    const docs = await ctx.db
      .query("protoLog")
      .withIndex("by_field_and_seq", (q) => q.eq("field", field).gt("seq", after))
      .take(limit);
    return { entries: docs.map((doc) => doc.entry), seq: docs.at(-1)?.seq ?? after };
  },
});

/**
 * Open a snapshot (§3.4): pin the head's tree under a hold, so collection keeps its pages and the
 * log from its seq, until the device closes it. Answers the hold, its seq and its root.
 */
export const open = mutation({
  args: { field: v.string(), writer: v.bytes() },
  returns: v.object({
    hold: v.string(),
    seq: v.number(),
    root: v.bytes(),
    count: v.number(),
    through: v.number(),
  }),
  handler: async (ctx, { field, writer }) => {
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
    // The opening writer's newest entry at or below the snapshot: its records through that counter
    // are in it, and every later one it holds pending is authored again on it (§2.7).
    const own = await ctx.db
      .query("protoLog")
      .withIndex("by_field_and_writer_and_seq", (q) =>
        q.eq("field", field).eq("writer", writer).lte("seq", doc.seq),
      )
      .order("desc")
      .first();
    return {
      hold,
      seq: doc.seq,
      root: buffer(Digest.root(top)),
      count: doc.count,
      through: own?.counter ?? -1,
    };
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
      levels: v.array(v.object({ pushes: v.number(), bytes: v.number() })),
      base: v.number(),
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
      levels: doc.levels,
      base: doc.base,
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
