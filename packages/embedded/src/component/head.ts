import { v } from "convex/values";

import { EmbeddedInvariantError } from "../lib/error";
import { Scalar, Writer } from "../sequence/proto/id";
import { Digest, Run } from "../sequence/proto/visible";
import { mutation, query } from "./server";
import { Bytes } from "./sequenced/bytes";
import { Copy } from "./sequenced/copy";
import { Fields } from "./sequenced/fields";
import { Secret } from "./sequenced/secret";
import { Spans } from "./sequenced/spans";
import { Writes } from "./sequenced/writes";

// A sequenced field's head row (protocol §4.2): its creation, a seed of text for the bench, and its
// counts.

/** Start a field: its head at seq 0, empty, and the driver row and secret every field shares. */
export const create = mutation({
  args: { field: v.string() },
  returns: v.null(),
  handler: async (ctx, { field }) => {
    if ((await new Fields(ctx.db).row(field)) !== null) return null;
    await ctx.db.insert("heads", {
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
    await Secret.open(ctx.db);
    if ((await ctx.db.query("sequencers").first()) === null)
      await ctx.db.insert("sequencers", { running: false, term: 0 });
    return null;
  },
});

const SAMPLE = "abcdefghijklmnopqrstuvwxyz ";

/**
 * Append `chars` characters to a field no entry has written yet, in runs of `run` scalars of one
 * seed writer, a clock left unused between runs so no two runs join: a run of 1 makes every
 * character its own leaf, and a run past the field's size is a document its writer typed in order.
 */
export const seed = mutation({
  args: { field: v.string(), chars: v.number(), run: v.number() },
  returns: v.object({ count: v.number(), pages: v.number() }),
  handler: async (ctx, { field, chars, run }) => {
    const writes = new Writes(ctx.db);
    const doc = await writes.row(field);
    if (doc === null || doc.seq !== 0)
      throw new EmbeddedInvariantError("sequencer: a seed of a written field");
    const writer = Writer.replica("proto-seed", field);
    const runs: Run[] = [];
    let text = "";
    for (let at = 0; at < chars; at += run) {
      const start = (doc.count + at) % SAMPLE.length;
      const len = Math.min(run, chars - at);
      const piece = SAMPLE.repeat(Math.ceil(len / SAMPLE.length) + 1).slice(start, start + len);
      const first = doc.count + at;
      runs.push(new Run(new Scalar(writer, first + Math.floor(first / run)), piece));
      text += piece;
    }
    const tree = writes.tree(doc.field, doc.top, doc.count, doc.head);
    await tree.replace(doc.count, doc.count, runs);
    const patch = await writes.pages(doc, tree);
    const whole = ((await new Copy(ctx.db, field).text(0)) ?? "") + text;
    for (const part of await ctx.db
      .query("bases")
      .withIndex("by_field_and_seq_and_part", (q) => q.eq("field", field).eq("seq", 0))
      .collect())
      await ctx.db.delete(part._id);
    await new Spans(ctx.db, field).base(0, 0, whole);
    await ctx.db.patch(doc._id, { ...patch, initial: tree.count });
    return { count: tree.count, pages: patch.pages ?? 0 };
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
      root: Bytes.buffer(
        Digest.root(
          doc.top === undefined ? undefined : { id: Bytes.of(doc.top.id), level: doc.top.level },
        ),
      ),
    };
  },
});

// Convex keeps this module's evaluated context for the next call it serves; the module keeps no
// state.
export const experimental_reuseContext = true;
