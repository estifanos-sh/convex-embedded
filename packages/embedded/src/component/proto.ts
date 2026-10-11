import { v } from "convex/values";

import { EmbeddedInvariantError } from "../lib/error";
import { sha256Bytes, sha256Text } from "../lib/sha";
import { Delta } from "../sequence/proto/delta";
import { Scalar, Writer } from "../sequence/proto/id";
import { Record } from "../sequence/proto/op";
import { Page, Tree } from "../sequence/proto/pages";
import { type Branch, type Logged, Push } from "../sequence/proto/push";
import { Digest, Run } from "../sequence/proto/visible";
import type { Doc } from "./_generated/dataModel";
import { type MutationCtx, mutation, query, type QueryCtx } from "./server";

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

class Fields {
  constructor(protected readonly db: QueryCtx["db"]) {}

  async row(field: string): Promise<Field | null> {
    return await this.db
      .query("protoFields")
      .withIndex("by_field", (q) => q.eq("field", field))
      .unique();
  }

  tree(doc: Field): Tree {
    return new Tree(
      async (id) => {
        const page = await this.db
          .query("protoPages")
          .withIndex("by_field_and_id", (q) => q.eq("field", doc.field).eq("id", buffer(id)))
          .first();
        if (page === null) throw new EmbeddedInvariantError("proto: a page the tree names");
        return Page.decode(bytes(page.data));
      },
      doc.top === undefined ? undefined : { id: bytes(doc.top.id), level: doc.top.level },
      doc.count,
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

  /** Write the pages `tree` made that are not stored; answers what changed in the counts. */
  async pages(doc: Field, tree: Tree): Promise<Partial<Field>> {
    const { written, dropped } = tree.changes();
    let fresh = 0;
    let reused = 0;
    for (const page of written) {
      const found = await this.db
        .query("protoPages")
        .withIndex("by_field_and_id", (q) => q.eq("field", doc.field).eq("id", buffer(page.id)))
        .first();
      if (found !== null) reused++;
      else {
        fresh++;
        await this.db.insert("protoPages", {
          field: doc.field,
          id: buffer(page.id),
          data: buffer(page.encode()),
        });
      }
    }
    return {
      top: tree.top === undefined ? undefined : { id: buffer(tree.top.id), level: tree.top.level },
      count: tree.count,
      pages: doc.pages + written.length - dropped.length,
      written: doc.written + fresh,
      reused: doc.reused + reused,
    };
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
    });
    return null;
  },
});

/**
 * Append `chars` characters to a field no entry has written yet, in runs of `run` scalars, each
 * run its own group of a seed writer, as a document typed a run at a time would hold them.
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
      const piece = SAMPLE.repeat(Math.ceil(run / SAMPLE.length) + 1).slice(
        start,
        start + Math.min(run, chars - at),
      );
      runs.push(new Run(new Scalar(writer, doc.count + at, 0, 0), piece));
      text += piece;
    }
    const tree = writes.tree(doc);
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
  returns: v.object({ text: v.string(), seq: v.number(), digest: v.string() }),
  handler: async (ctx, { field, writer, base }) => {
    const fields = new Fields(ctx.db);
    const doc = await fields.row(field);
    if (doc === null) return { text: "", seq: 0, digest: sha256Text("") };
    const head = await fields.text(doc);
    const branch = await fields.branch(doc, bytes(writer), base);
    const text = new Push(fields.tree(doc), doc.seq, bytes(writer), branch).base(base, head);
    return { text, seq: doc.seq, digest: sha256Text(text) };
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
    const writes = new Writes(ctx.db);
    const doc = await writes.row(args.field);
    if (doc === null) return { outcome: "missing", seq: 0, readyThrough };
    if (doc.seq !== args.seq || sha256Text(args.base) !== args.digest)
      throw new EmbeddedInvariantError("proto: a commit's base is not the one prepare handed over");
    const tree = writes.tree(doc);
    const branch = await writes.branch(doc, writer, record.base);
    const committed = await new Push(tree, doc.seq, writer, branch).commit(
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
      const last = doc.last;
      await ctx.db.patch(doc._id, {
        ...pages,
        ...copy,
        seq,
        last: { writer: author, seq },
        prior: last === undefined || last.writer === author ? doc.prior : last.seq,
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
    if (replica === null)
      await ctx.db.insert("protoReplicas", { writer: hex, readyThrough: record.counter });
    else await ctx.db.patch(replica._id, { readyThrough: record.counter });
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

/** The visible state at the head as its leaf pages, and its root. */
export const snapshot = query({
  args: { field: v.string() },
  returns: v.object({ seq: v.number(), pages: v.array(v.bytes()), root: v.bytes() }),
  handler: async (ctx, { field }) => {
    const fields = new Fields(ctx.db);
    const doc = await fields.row(field);
    if (doc === null) return { seq: 0, pages: [], root: buffer(Digest.root(undefined)) };
    const tree = fields.tree(doc);
    const pages = await tree.pages();
    return {
      seq: doc.seq,
      pages: pages.map((page) => buffer(page.encode())),
      root: buffer(tree.root),
    };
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
    };
  },
});

// Convex keeps this module's evaluated context for the next call it serves; the module keeps no
// state.
export const experimental_reuseContext = true;
