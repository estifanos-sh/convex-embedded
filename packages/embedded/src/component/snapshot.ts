import { v } from "convex/values";

import { EmbeddedInvariantError } from "../lib/error";
import { LIMITS } from "../lib/limits";
import { Writer } from "../sequence/proto/id";
import { Digest } from "../sequence/proto/visible";
import { internal } from "./_generated/api";
import { Meter } from "./meter";
import { internalMutation, mutation, query } from "./server";
import { Bytes } from "./sequenced/bytes";
import { Capabilities, capabilityValidator } from "./sequenced/capabilities";
import { Fields } from "./sequenced/fields";
import { Snapshots } from "./sequenced/snapshots";
import { Writes } from "./sequenced/writes";

// A sequenced field's snapshot (protocol §3.4): `open` pins the head under a hold, `read` pages
// its visible tree, `close` releases it, each under the capability of the field's caller.

const holdArgs = {
  hold: v.string(),
  identity: v.optional(v.string()),
  cap: v.optional(v.string()),
};

/**
 * Open a snapshot: pin the head's tree under a hold, so collection keeps its pages and the log
 * from its seq, until the device closes it. Its caller shows a capability of the field at or past
 * the log's floor; it answers the hold, its seq, its root, the hold's capability, and which of the
 * opener's `pending` records it holds.
 */
export const open = mutation({
  args: {
    field: v.string(),
    writer: v.bytes(),
    pending: v.array(v.number()),
    identity: v.optional(v.string()),
    seq: v.number(),
    cap: v.optional(v.string()),
  },
  returns: v.object({
    hold: v.string(),
    seq: v.number(),
    root: v.bytes(),
    count: v.number(),
    held: v.array(v.number()),
    capability: capabilityValidator,
  }),
  handler: async (ctx, { field, writer, pending, identity, seq, cap }) => {
    const doc = await new Fields(ctx.db).row(field);
    if (doc === null) throw new EmbeddedInvariantError("sequencer: a snapshot of no field");
    const capabilities = await Capabilities.open(ctx.db);
    capabilities.check(identity, field, seq, cap, doc.floor);
    const hold = await ctx.db.insert("snapshots", {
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
    const top =
      doc.top === undefined ? undefined : { id: Bytes.of(doc.top.id), level: doc.top.level };
    // A merged record that has left the queue was placed by a batch this transaction reads past,
    // so the snapshot holds it; every other one the device holds pending is authored again on it
    // (§2.7). The device's pushes run in order before this, so each of `pending` has been pushed.
    const hex = new Writer(Bytes.of(writer)).hex;
    const kept: number[] = [];
    for (const counter of pending) {
      const record = await ctx.db
        .query("records")
        .withIndex("by_hex_and_counter", (q) => q.eq("hex", hex).eq("counter", counter))
        .unique();
      if (record === null || record.field !== field || !record.merged) continue;
      const queued = await ctx.db
        .query("queue")
        .withIndex("by_record", (q) => q.eq("record", record._id))
        .first();
      if (queued === null) kept.push(counter);
    }
    return {
      hold,
      seq: doc.seq,
      root: Bytes.buffer(Digest.root(top)),
      count: doc.count,
      held: kept,
      capability: { seq: doc.seq, cap: capabilities.cap(identity, field, doc.seq) },
    };
  },
});

/**
 * One answer page of a held snapshot: the leaf pages from scalar `after`, and where to go on. A
 * page holds at most `snapshotPages` leaf pages and stops past `snapshotBytes`, so a device stages
 * a bounded answer whatever the field's size.
 */
export const read = query({
  args: { ...holdArgs, after: v.number() },
  returns: v.object({ pages: v.array(v.bytes()), next: v.number(), done: v.boolean() }),
  handler: async (ctx, args) => {
    const hold = await new Snapshots(ctx.db).held(args);
    if (hold === null)
      throw new EmbeddedInvariantError("sequencer: a snapshot read after its close");
    const tree = new Fields(ctx.db).tree(hold.field, hold.top, hold.count, hold.head);
    const pages = await tree.pages(args.after, LIMITS.snapshotPages, LIMITS.snapshotBytes);
    const next = args.after + pages.reduce((sum, page) => sum + page.count, 0);
    return {
      pages: pages.map((page) => Bytes.buffer(page.encode())),
      next,
      done: next >= hold.count,
    };
  },
});

/** Close a snapshot: its pages are no longer pinned, and collection drains what it held back. */
export const close = mutation({
  args: holdArgs,
  returns: v.null(),
  handler: async (ctx, args) => {
    const hold = await new Snapshots(ctx.db).held(args);
    if (hold === null) return null;
    await ctx.db.delete(hold._id);
    const doc = await new Fields(ctx.db).row(hold.field);
    if (doc === null) return null;
    const holds = doc.holds - 1;
    await ctx.db.patch(doc._id, { holds, pinned: holds === 0 ? undefined : doc.pinned });
    if (holds === 0)
      await ctx.scheduler.runAfter(0, internal.snapshot.collect, { field: hold.field });
    return null;
  },
});

/** Collect the garbage a closed snapshot held back, as much a step as the meter leaves room for. */
export const collect = internalMutation({
  args: { field: v.string() },
  returns: v.null(),
  handler: async (ctx, { field }) => {
    const doc = await new Fields(ctx.db).row(field);
    if (doc === null || doc.holds > 0) return null;
    if (await new Writes(ctx.db).collect(field, new Meter(ctx)))
      await ctx.scheduler.runAfter(0, internal.snapshot.collect, { field });
    return null;
  },
});

// Convex keeps this module's evaluated context for the next call it serves; the module keeps no
// state.
export const experimental_reuseContext = true;
