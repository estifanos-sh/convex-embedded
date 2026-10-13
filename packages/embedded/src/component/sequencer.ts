import { v } from "convex/values";
import { EmbeddedInvariantError } from "../lib/error";
import { LIMITS } from "../lib/limits";
import { Diff } from "../sequence/proto/diff";
import { Scalar, Writer } from "../sequence/proto/id";
import { Record } from "../sequence/proto/op";
import { Push } from "../sequence/proto/push";
import { Digest, Run } from "../sequence/proto/visible";
import { internal } from "./_generated/api";
import type { Id } from "./_generated/dataModel";
import { Meter } from "./meter";
import { answerValidator, type Based, baseValidator } from "./sequenced/answers";
import { Base, type Batched } from "./sequenced/base";
import { Batch } from "./sequenced/batch";
import { Bytes } from "./sequenced/bytes";
import { Capabilities, capabilityValidator } from "./sequenced/capabilities";
import { envelopeValidator } from "./sequenced/claim";
import { Copy } from "./sequenced/copy";
import { Driver } from "./sequenced/driver";
import { Fields } from "./sequenced/fields";
import { Hosted } from "./sequenced/hosted";
import { Log } from "./sequenced/log";
import { Replicas } from "./sequenced/replicas";
import { Secret } from "./sequenced/secret";
import { Snapshots } from "./sequenced/snapshots";
import { Spans } from "./sequenced/spans";
import { Writes } from "./sequenced/writes";
import { internalAction, internalMutation, internalQuery, mutation, query } from "./server";

// The sequenced protocol's functions (protocol §4.2): the push, the driver that places every
// field's queue in batches, the disclosure and feed, the snapshot, and a field's head, in one
// module as the prototype measured them (findings 55–66), so one evaluated context serves every
// call the sequencer makes.

// The sequenced push (protocol §4.2): a record's handler runs in the application between `ahead`,
// which answers the base `B` it reads, and `enqueue`, which compiles its write against that same
// `B` (model A), decides merge, Head or none, and queues it for its field's sequencer. A push reads
// only rows no other transaction writes, so pushes never conflict.

/** `B` for one record queued for the sequencer. */
export const ahead = query({
  args: { field: v.string(), writer: v.bytes(), base: v.number(), pending: v.array(v.number()) },
  returns: baseValidator,
  handler: async (ctx, { field, writer, base, pending }) =>
    await (await Base.open(ctx.db)).read(field, Bytes.of(writer), base, pending, new Map()),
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
  returns: v.array(baseValidator),
  handler: async (ctx, { writer, records }) => {
    const base = await Base.open(ctx.db);
    const batch = new Map<number, Batched>();
    const out: Based[] = [];
    for (const { field, base: seq, pending, record: encoded } of records) {
      const read = await base.read(field, Bytes.of(writer), seq, pending, batch);
      out.push(read);
      const record = Record.decode(Bytes.of(encoded));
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
 * The push of a queued record: admission by its replica's row, the handler's write compiled
 * against the `B` `ahead` handed over, and the record queued for the sequencer. It writes only the
 * replica's own rows and reads nothing another replica's push or a sequencer batch writes, so
 * pushes do not conflict; its outcome is decided here, and its seq when the sequencer places it.
 */
export const enqueue = mutation({
  args: {
    field: v.string(),
    writer: v.bytes(),
    record: v.bytes(),
    push: envelopeValidator,
    base: baseValidator,
    written: v.string(),
    acked: v.number(),
  },
  returns: answerValidator,
  handler: async (ctx, args) => {
    const writer = Bytes.of(args.writer);
    const secret = await Secret.read(ctx.db);
    const replicas = await Replicas.open(ctx.db, secret, args);
    const { record } = replicas;
    const answered = replicas.answer();
    if (answered !== undefined) return answered;
    new Base(ctx.db, secret).verify(writer, args.field, record.base, args.base);
    const compiled = Push.compile(record, args.base.text, args.written);
    if (compiled === undefined) return await replicas.settle("none", -1);
    const queued = await ctx.db.insert("records", {
      field: args.field,
      writer: args.writer,
      hex: new Writer(writer).hex,
      counter: record.counter,
      base: record.base,
      clock: record.clock,
      merged: compiled.merged,
      changes: Bytes.buffer(Record.changes(compiled.changes)),
      removed: compiled.removed,
    });
    await ctx.db.insert("queue", { field: args.field, record: queued, needs: args.base.needs });
    await ctx.scheduler.runAfter(0, internal.sequencer.wake, {});
    return await replicas.settle(compiled.merged ? "merge" : "head", -1);
  },
});

/**
 * Settle a record whose handler threw, or that crossed a Convex limit alone: its counter is spent
 * and its receipt answers `outcome`, so its replica's later records are admitted in order. Nothing
 * is queued.
 */
export const refuse = mutation({
  args: {
    field: v.string(),
    writer: v.bytes(),
    record: v.bytes(),
    push: envelopeValidator,
    acked: v.number(),
    outcome: v.union(v.literal("rejected"), v.literal("limitExceeded")),
  },
  returns: answerValidator,
  handler: async (ctx, args) => {
    const replicas = await Replicas.open(ctx.db, await Secret.read(ctx.db), args);
    return replicas.answer() ?? (await replicas.settle(args.outcome, -1));
  },
});

const hostedValidator = v.object({
  seq: v.number(),
  text: v.string(),
  token: v.string(),
  needs: v.number(),
});

/** `B` for a mutation no device ran: the field's head, with its hosted writer's queued records. */
export const hosted = query({
  args: { field: v.string() },
  returns: hostedValidator,
  handler: async (ctx, { field }) => await new Hosted(field).read(ctx.db),
});

/**
 * The write of a mutation no device ran: its compile against the `B` `hosted` handed over, queued
 * under the field's hosted writer.
 */
export const write = mutation({
  args: { field: v.string(), base: hostedValidator, written: v.string() },
  returns: v.union(v.literal("merge"), v.literal("none")),
  handler: async (ctx, { field, base, written }) =>
    await new Hosted(field).write(ctx, base, written),
});

// The sequencer's driver (protocol §4.2, `Driver`): one action places every field's queue in
// batches, started by a push's wake and stopped, resumed and relayed under a term.

/**
 * A push's wake: start the sequencer driver unless it runs. A wake that finds it running writes
 * nothing, so it conflicts with nothing; the driver reads every queue before it stops, so a record
 * queued while it ran is placed by it.
 */
export const wake = internalMutation({
  args: {},
  returns: v.null(),
  handler: async (ctx) => {
    const driver = await ctx.db.query("sequencers").first();
    if (driver === null) return null;
    if (driver.running) {
      // A driver whose job is gone (it failed, or was canceled) runs nothing: start another.
      const job = driver.job === undefined ? null : await ctx.db.system.get(driver.job);
      if (job === null || job.state.kind === "pending" || job.state.kind === "inProgress")
        return null;
    }
    const term = driver.term + 1;
    const job = await ctx.scheduler.runAfter(0, internal.sequencer.drive, { term });
    await ctx.db.patch(driver._id, { running: true, job, term });
    return null;
  },
});

export const drive = internalAction({
  args: { term: v.number() },
  returns: v.null(),
  handler: async (ctx, { term }) => {
    await new Driver(ctx, term).run();
    return null;
  },
});

/** Hand the driver's term to a fresh `drive`, recording its job so a wake can tell it lives. */
export const relay = internalMutation({
  args: { term: v.number() },
  returns: v.null(),
  handler: async (ctx, { term }) => {
    const driver = await ctx.db.query("sequencers").first();
    if (driver === null || driver.term !== term) return null;
    const job = await ctx.scheduler.runAfter(0, internal.sequencer.drive, { term });
    await ctx.db.patch(driver._id, { job });
    return null;
  },
});

/**
 * Every field's oldest `limit` queued records, in arrival order, but those of the batches `after`
 * (placed, or being placed as this reads): the next batch of each. A listing reads at most
 * `sequencerListing` queue documents, so a long backlog never fills a query.
 */
export const queued = internalQuery({
  args: { limit: v.number(), after: v.array(v.id("queue")) },
  returns: v.array(v.object({ field: v.string(), ids: v.array(v.id("queue")) })),
  handler: async (ctx, { limit, after }) => {
    const placing = new Set<string>(after);
    const fields = new Map<string, Id<"queue">[]>();
    let read = 0;
    for await (const entry of ctx.db.query("queue")) {
      if (++read > LIMITS.sequencerListing) break;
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
    const driver = await ctx.db.query("sequencers").first();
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
    const driver = await ctx.db.query("sequencers").first();
    if (driver === null || driver.term !== term || driver.running) return false;
    await ctx.db.patch(driver._id, { running: true });
    return true;
  },
});

/** One batch of a field's sequencer chain, for its `drive` action. */
export const sequence = internalMutation({
  args: { field: v.string(), ids: v.array(v.id("queue")) },
  returns: v.null(),
  handler: async (ctx, { field, ids }) => {
    await new Batch(ctx).place(field, ids);
    return null;
  },
});

// A sequenced field's disclosure and feed (protocol §2.3, §3.4): what a page answer mints for a
// field it read, and the canonical entries a device follows from there, each answer minting the
// capability of the seq it reaches.

/**
 * The capability of a field its caller's page discloses: the head's seq and `cap(I, F, seq)`.
 * The application calls it only from a page whose run read the field.
 */
export const disclose = query({
  args: { field: v.string(), identity: v.optional(v.string()) },
  returns: capabilityValidator,
  handler: async (ctx, { field, identity }) => {
    const doc = await new Fields(ctx.db).row(field);
    if (doc === null) throw new EmbeddedInvariantError("sequencer: a disclosure of no field");
    return { seq: doc.seq, cap: (await Capabilities.open(ctx.db)).cap(identity, field, doc.seq) };
  },
});

/**
 * The canonical entries past `after`, at most `limit` of them: one answer page of the feed, read
 * under the capability of a seq at or past the log's floor, and answering the capability of the
 * newest seq it or that capability reaches, which the device keeps for its next read.
 */
export const feed = query({
  args: {
    field: v.string(),
    identity: v.optional(v.string()),
    after: v.number(),
    limit: v.number(),
    seq: v.number(),
    cap: v.optional(v.string()),
  },
  returns: v.object({
    entries: v.array(v.bytes()),
    seq: v.number(),
    capability: capabilityValidator,
  }),
  handler: async (ctx, { field, identity, after, limit, seq, cap }) => {
    const doc = await new Fields(ctx.db).row(field);
    if (doc === null) throw new EmbeddedInvariantError("sequencer: a feed of no field");
    const capabilities = await Capabilities.open(ctx.db);
    capabilities.check(identity, field, seq, cap, doc.floor);
    const rows = await new Log(ctx.db, field).after(
      after,
      Math.min(limit, LIMITS.arrayItems),
      new Meter(ctx),
    );
    const reached = rows.at(-1)?.seq ?? after;
    const newest = Math.max(reached, seq);
    return {
      entries: rows.map((row) => row.entry),
      seq: reached,
      capability: { seq: newest, cap: capabilities.cap(identity, field, newest) },
    };
  },
});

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
      await ctx.scheduler.runAfter(0, internal.sequencer.collect, { field: hold.field });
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
      await ctx.scheduler.runAfter(0, internal.sequencer.collect, { field });
    return null;
  },
});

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
