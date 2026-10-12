import { v } from "convex/values";

import { EmbeddedInvariantError } from "../lib/error";
import { sha256Bytes } from "../lib/sha";
import { Delta } from "../sequence/proto/delta";
import { Scalar, Writer } from "../sequence/proto/id";
import { Record } from "../sequence/proto/op";
import { Page, Tree } from "../sequence/proto/pages";
import { type Branch, Handoff, type Logged, Push } from "../sequence/proto/push";
import { Digest, Run } from "../sequence/proto/visible";
import { internal } from "./_generated/api";
import type { Doc, Id } from "./_generated/dataModel";
import { internalMutation, type MutationCtx, mutation, query, type QueryCtx } from "./server";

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
/** Leaf pages a snapshot answer page carries. */
const SNAPSHOT_PAGES = 256;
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

  /** The tree whose top is `top`: the field's head, or a snapshot's held root. */
  tree(field: string, top: { id: ArrayBuffer; level: number } | undefined, count: number): Tree {
    return new Tree(
      async (id) => {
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
    ).map((row) => Fields.#logged(row));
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
    ).map((row) => Fields.#logged(row));
    const length =
      below[0]?.seq === floor - 1 ? below[0].length : floor - 1 === 0 ? doc.initial : 0;
    return { length, logged: [...below.filter((entry) => entry.seq >= floor), ...past], floor };
  }

  static #logged(row: Doc<"protoLog">): Logged {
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
   * no hold pins is garbage. Answers what changed in the counts.
   */
  async pages(doc: Field, tree: Tree): Promise<Partial<Field>> {
    const { written, dropped } = tree.changes();
    let fresh = 0;
    let reused = 0;
    let stored = doc.stored;
    for (const page of written) {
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
        fresh++;
        stored++;
        await this.db.insert("protoPages", {
          field: doc.field,
          id: buffer(page.id),
          data: buffer(page.encode()),
        });
      }
    }
    for (const id of dropped) {
      const key = Array.from(id, (byte) => byte.toString(16).padStart(2, "0")).join("");
      const row = this.loaded.get(key);
      if (row === undefined) throw new EmbeddedInvariantError("proto: a dropped page not loaded");
      if (doc.holds > 0) await this.db.insert("protoGarbage", { field: doc.field, id: buffer(id) });
      else {
        await this.db.delete(row);
        stored--;
      }
    }
    return {
      top: tree.top === undefined ? undefined : { id: buffer(tree.top.id), level: tree.top.level },
      count: tree.count,
      pages: doc.pages + written.length - dropped.length,
      written: doc.written + fresh,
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
    const dead = await this.db
      .query("protoLog")
      .withIndex("by_field_and_seq", (q) => q.eq("field", doc.field).lt("seq", floor))
      .take(PAY);
    for (const row of dead) await this.db.delete(row._id);
    return { since, checkpoints, floor, dropped: doc.dropped + dead.length };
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
    });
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
    const tree = writes.tree(doc.field, doc.top, doc.count);
    await tree.replace(doc.count, doc.count, runs);
    const patch = await writes.pages(doc, tree);
    const copy = await writes.rebase(field, (await writes.text(doc)) + text);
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
      fields.tree(doc.field, doc.top, doc.count),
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
  },
  returns: v.object({ outcome: v.string(), seq: v.number(), readyThrough: v.number() }),
  handler: async (ctx, args) => {
    const writer = bytes(args.writer);
    const hex = new Writer(writer).hex;
    const record = Record.decode(bytes(args.record));
    const claim = sha256Bytes(
      new Uint8Array([...new TextEncoder().encode(args.field), 0, ...bytes(args.record)]),
    );
    const receipt = await ctx.db
      .query("protoLedger")
      .withIndex("by_writer_and_counter", (q) => q.eq("writer", hex).eq("counter", record.counter))
      .unique();
    const replica = await ctx.db
      .query("protoReplicas")
      .withIndex("by_writer", (q) => q.eq("writer", hex))
      .unique();
    const readyThrough = replica?.readyThrough ?? -1;
    if (receipt !== null)
      return {
        outcome: receipt.claim === claim ? receipt.outcome : "reclaimed",
        seq: receipt.seq,
        readyThrough,
      };
    if (record.counter !== readyThrough + 1)
      return { outcome: "out-of-order", seq: 0, readyThrough };
    // A record minting below its replica's clock would reuse an id an earlier record minted.
    if (record.clock < (replica?.clock ?? 0)) return { outcome: "clock", seq: 0, readyThrough };
    const writes = new Writes(ctx.db);
    const doc = await writes.row(args.field);
    if (doc === null) return { outcome: "missing", seq: 0, readyThrough };
    const handed = args.branch === undefined ? undefined : bytes(args.branch);
    if (doc.seq !== args.seq || handoff(args.base, handed) !== args.digest)
      throw new EmbeddedInvariantError("proto: a commit's base is not the one prepare handed over");
    const tree = writes.tree(doc.field, doc.top, doc.count);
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
    await ctx.db.insert("protoLedger", {
      writer: hex,
      counter: record.counter,
      field: args.field,
      claim,
      outcome,
      seq,
    });
    const clock = record.clock + Record.minted(record.changes);
    if (replica === null)
      await ctx.db.insert("protoReplicas", { writer: hex, readyThrough: record.counter, clock });
    else await ctx.db.patch(replica._id, { readyThrough: record.counter, clock });
    return { outcome, seq, readyThrough: record.counter };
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
  args: { field: v.string() },
  returns: v.object({ hold: v.string(), seq: v.number(), root: v.bytes(), count: v.number() }),
  handler: async (ctx, { field }) => {
    const doc = await new Fields(ctx.db).row(field);
    if (doc === null) throw new EmbeddedInvariantError("proto: a snapshot of no field");
    const hold = await ctx.db.insert("protoHolds", {
      field,
      seq: doc.seq,
      ...(doc.top === undefined ? {} : { top: doc.top }),
      count: doc.count,
    });
    await ctx.db.patch(doc._id, {
      holds: doc.holds + 1,
      pinned: Math.min(doc.pinned ?? doc.seq, doc.seq),
    });
    const top = doc.top === undefined ? undefined : { id: bytes(doc.top.id), level: doc.top.level };
    return { hold, seq: doc.seq, root: buffer(Digest.root(top)), count: doc.count };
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
    const tree = new Fields(ctx.db).tree(hold.field, hold.top, hold.count);
    const pages = await tree.pages(args.after, SNAPSHOT_PAGES);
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
