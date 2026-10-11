import { v } from "convex/values";

import { Writer } from "../sequence/proto/id";
import { Record } from "../sequence/proto/op";
import { type Head, type Logged, Push } from "../sequence/proto/push";
import { Runs } from "../sequence/proto/visible";
import type { Doc } from "./_generated/dataModel";
import { mutation, query, type QueryCtx } from "./server";

// Protocol v19's prototype push, feed and snapshot for text fields (`sequence/proto`). A record's
// handler runs in the application, between `prepare`, which answers the base it reads, and
// `commit`, which compiles its write against that base and merges or answers Head (model A).

const buffer = (bytes: Uint8Array): ArrayBuffer => bytes.slice().buffer;
const bytes = (value: ArrayBuffer): Uint8Array => new Uint8Array(value);

class Field {
  constructor(private readonly ctx: QueryCtx) {}

  async head(field: string): Promise<{ doc: Doc<"protoFields">; head: Head } | null> {
    const doc = await this.ctx.db
      .query("protoFields")
      .withIndex("by_field", (q) => q.eq("field", field))
      .unique();
    if (doc === null) return null;
    return { doc, head: { seq: doc.seq, runs: Runs.decode(bytes(doc.runs)) } };
  }

  /**
   * The push of a record by `writer` on `base` against `head`: the log past the oldest base its
   * writer still has in play, and the visible length below it.
   */
  async push(field: string, head: Head, writer: Uint8Array, base: number): Promise<Push> {
    const past = (
      await this.ctx.db
        .query("protoLog")
        .withIndex("by_field_and_seq", (q) => q.eq("field", field).gt("seq", base))
        .collect()
    ).map((doc) => Field.#logged(doc));
    const floor = Push.floor(writer, base, past);
    const below = (
      await this.ctx.db
        .query("protoLog")
        .withIndex("by_field_and_seq", (q) =>
          q
            .eq("field", field)
            .gte("seq", floor - 1)
            .lte("seq", base),
        )
        .collect()
    ).map((doc) => Field.#logged(doc));
    const length = below[0]?.seq === floor - 1 ? below[0].length : 0;
    const logged = [...below.filter((entry) => entry.seq >= floor), ...past];
    return new Push(head, writer, length, logged, floor);
  }

  static #logged(doc: Doc<"protoLog">): Logged {
    return {
      seq: doc.seq,
      base: doc.base,
      writer: bytes(doc.writer),
      counter: doc.counter,
      changes: bytes(doc.changes),
      removed: doc.removed,
      entry: bytes(doc.entry),
      erased: doc.erased,
      length: doc.length,
    };
  }
}

export const create = mutation({
  args: { field: v.string() },
  returns: v.null(),
  handler: async (ctx, { field }) => {
    if ((await new Field(ctx).head(field)) !== null) return null;
    await ctx.db.insert("protoFields", { field, seq: 0, runs: buffer(new Runs().encode()) });
    return null;
  },
});

/** `B`, the text a record's handler reads: canonical(base) and its writer's entries past it. */
export const prepare = query({
  args: { field: v.string(), writer: v.bytes(), base: v.number() },
  returns: v.string(),
  handler: async (ctx, { field, writer, base }) => {
    const reader = new Field(ctx);
    const found = await reader.head(field);
    if (found === null) return "";
    return (await reader.push(field, found.head, bytes(writer), base)).base(base);
  },
});

/** Commit a record whose handler wrote `written` against `prepare`'s base. */
export const commit = mutation({
  args: { field: v.string(), writer: v.bytes(), record: v.bytes(), written: v.string() },
  returns: v.object({ outcome: v.string(), seq: v.number(), readyThrough: v.number() }),
  handler: async (ctx, args) => {
    const writer = bytes(args.writer);
    const hex = new Writer(writer).hex;
    const record = Record.decode(bytes(args.record));
    const receipt = await ctx.db
      .query("protoLedger")
      .withIndex("by_writer_and_counter", (q) => q.eq("writer", hex).eq("counter", record.counter))
      .unique();
    const admission = await ctx.db
      .query("protoWriters")
      .withIndex("by_field_and_writer", (q) => q.eq("field", args.field).eq("writer", hex))
      .unique();
    const readyThrough = admission?.readyThrough ?? -1;
    if (receipt !== null) return { outcome: receipt.outcome, seq: receipt.seq, readyThrough };
    if (record.counter !== readyThrough + 1)
      return { outcome: "out-of-order", seq: 0, readyThrough };
    const reader = new Field(ctx);
    const found = await reader.head(args.field);
    if (found === null) return { outcome: "missing", seq: 0, readyThrough };
    const push = await reader.push(args.field, found.head, writer, record.base);
    const committed = push.commit(record, args.written);
    let outcome = "none";
    let seq = found.head.seq;
    if (committed !== undefined) {
      outcome = committed.merged ? "merge" : "head";
      const { logged, head } = committed;
      seq = head.seq;
      await ctx.db.insert("protoLog", {
        field: args.field,
        seq: logged.seq,
        base: logged.base,
        writer: buffer(logged.writer),
        counter: logged.counter,
        changes: buffer(logged.changes),
        removed: logged.removed,
        entry: buffer(logged.entry),
        erased: logged.erased,
        length: logged.length,
      });
      await ctx.db.patch(found.doc._id, { seq: head.seq, runs: buffer(head.runs.encode()) });
    }
    await ctx.db.insert("protoLedger", { writer: hex, counter: record.counter, outcome, seq });
    if (admission === null)
      await ctx.db.insert("protoWriters", {
        field: args.field,
        writer: hex,
        readyThrough: record.counter,
      });
    else await ctx.db.patch(admission._id, { readyThrough: record.counter });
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

/** The visible state at the head, with its ids, and its root. */
export const snapshot = query({
  args: { field: v.string() },
  returns: v.object({ seq: v.number(), runs: v.bytes(), root: v.bytes() }),
  handler: async (ctx, { field }) => {
    const found = await new Field(ctx).head(field);
    const runs = found?.head.runs ?? new Runs();
    return { seq: found?.head.seq ?? 0, runs: buffer(runs.encode()), root: buffer(runs.root) };
  },
});

// Convex keeps this module's evaluated context for the next call it serves; the module keeps no
// state.
export const experimental_reuseContext = true;
