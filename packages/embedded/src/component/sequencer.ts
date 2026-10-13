import { v } from "convex/values";
import { EmbeddedInvariantError } from "../lib/error";
import { LIMITS } from "../lib/limits";
import { Diff } from "../sequence/diff";
import { Id as Scalar, Writer } from "../sequence/id";
import { type Canon, decodeRecord, editBytes, writeMinted } from "../sequence/op";
import { Record } from "../sequence/text/push";
import { Digest } from "../sequence/digest";
import { Run } from "../sequence/text/visible";
import { internal } from "./_generated/api";
import type { Id } from "./_generated/dataModel";
import { Meter } from "./meter";
import {
  answerValidator,
  type Based,
  baseValidator,
  effectsValidator,
  errorValidator,
} from "./sequenced/answers";
import { Base, type Batched, batchedKey } from "./sequenced/base";
import { Batch } from "./sequenced/batch";
import { Bytes } from "./sequenced/bytes";
import { Capabilities, capabilityValidator } from "./sequenced/capabilities";
import { envelopeValidator } from "./sequenced/claim";
import { Compile } from "./sequenced/compile";
import { Copy } from "./sequenced/copy";
import { Driver } from "./sequenced/driver";
import { Fields } from "./sequenced/fields";
import { Hosted } from "./sequenced/hosted";
import { Log } from "./sequenced/log";
import { Owns } from "./sequenced/owns";
import { Render } from "./sequenced/render";
import { Replicas } from "./sequenced/replicas";
import { Secret } from "./sequenced/secret";
import { Snapshots } from "./sequenced/snapshots";
import { Spans } from "./sequenced/spans";
import { Unfold } from "./sequenced/unfold";
import { Bases } from "./sequenced/versions";
import { Writes } from "./sequenced/writes";
import { internalAction, internalMutation, internalQuery, mutation, query } from "./server";

// The sequenced protocol's functions (protocol §4.2): the push, the driver that places every
// field's queue in batches, the disclosure and feed, the snapshot, and a field's head, in one
// module as the prototype measured them (findings 55–66), so one evaluated context serves every
// call the sequencer makes.

// The sequenced push (protocol §4.2, D43): a device's batch runs each record's handler in the
// application, after `admit` answers every record that does not run (a receipt, an acknowledged,
// out-of-order or clock-refused counter); `ahead` and `aheads` answer the base `B` each field reads,
// and `enqueue` compiles the record's writes against those same `B` (model A), decides merge, Head
// or none, and queues each field's write for its field's sequencer. A push reads only rows no
// other transaction writes, so pushes never conflict.

const readValidator = v.object({ field: v.string(), kind: v.optional(v.any()), base: v.number() });

/**
 * What each record of a device's batch gets before its handler runs, in order, as if every record
 * admitted before it settles: an answer of its own, or `null` when it is admitted and runs.
 */
export const admit = query({
  args: {
    writer: v.bytes(),
    records: v.array(v.object({ record: v.bytes(), push: envelopeValidator })),
  },
  returns: v.array(v.union(v.null(), answerValidator)),
  handler: async (ctx, { writer, records }) => {
    const claimed = records.map((pushed) => Replicas.claim(writer, pushed));
    const replicaId = records[0]?.push.replicaId ?? "";
    const capabilities = await Capabilities.open(ctx.db);
    const row = await Replicas.row(ctx.db, new Writer(Bytes.of(writer)).hex);
    return Replicas.admit(row, (counter) => capabilities.handle(replicaId, counter), claimed).map(
      (answered) => answered ?? null,
    );
  },
});

/** `B` of one field for a record queued for the sequencer. */
export const ahead = query({
  args: {
    field: v.string(),
    kind: v.optional(v.any()),
    writer: v.bytes(),
    base: v.number(),
    pending: v.array(v.number()),
  },
  returns: baseValidator,
  handler: async (ctx, { field, kind, writer, base, pending }) =>
    await (await Base.open(ctx.db)).read(field, kind, Bytes.of(writer), base, pending, new Map()),
});

/**
 * The `B` of every field each record of one device batch reads, in order, in one call: each as
 * `ahead` answers it once the records before it in the batch have merged as they were authored,
 * which is exactly the record rows each one's push writes when it merges. A later record's `B`
 * holds only while every record before it merged; past one that did not, its push reads `ahead`
 * again.
 */
export const aheads = query({
  args: {
    writer: v.bytes(),
    records: v.array(
      v.object({ record: v.bytes(), pending: v.array(v.number()), reads: v.array(readValidator) }),
    ),
  },
  returns: v.array(v.array(baseValidator)),
  handler: async (ctx, { writer, records }) => {
    const base = await Base.open(ctx.db);
    const author = new Writer(Bytes.of(writer));
    const batch = new Map<string, Batched>();
    const out: Based[][] = [];
    for (const { record: encoded, pending, reads } of records) {
      const record = decodeRecord(Bytes.of(encoded));
      const based: Based[] = [];
      for (const read of reads)
        based.push(await base.read(read.field, read.kind, author.bytes, read.base, pending, batch));
      out.push(based);
      let clock = record.clock;
      for (const write of record.fields) {
        const field = new TextDecoder().decode(write.field);
        const at = reads.findIndex((read) => read.field === field);
        const read = based[at];
        if (read !== undefined) {
          const key = batchedKey(record.counter, field);
          if (read.text !== undefined) {
            const changes = Record.parse(editBytes(write.edits));
            batch.set(key, {
              kind: "text",
              pending: {
                merged: true,
                base: write.base,
                clock,
                changes,
                removed: Diff.removed(read.text, changes),
              },
            });
          } else
            batch.set(key, {
              kind: "state",
              own: {
                counter: record.counter,
                base: write.base,
                clock,
                writer: author,
                edits: write.edits,
                fixes: read.fixes === undefined ? [] : Owns.parse(Bytes.of(read.fixes)),
              },
            });
        }
        clock += writeMinted(write);
      }
    }
    return out;
  },
});

/**
 * The push of an admitted record: its run's writes compiled against the `B` each read (handed
 * over sealed), each field's write queued for its sequencer, and its receipt settled with what its
 * run did besides (`effects`). It writes only the replica's own rows and reads nothing another
 * replica's push or a sequencer batch writes, so pushes do not conflict; its outcome is decided
 * here, and each field's seq when its sequencer places it.
 */
export const enqueue = mutation({
  args: {
    writer: v.bytes(),
    record: v.bytes(),
    push: envelopeValidator,
    acked: v.number(),
    writes: v.array(
      v.object({
        field: v.string(),
        kind: v.optional(v.any()),
        base: baseValidator,
        written: v.any(),
      }),
    ),
    effects: v.optional(effectsValidator),
  },
  returns: answerValidator,
  handler: async (ctx, args) => {
    const writer = Bytes.of(args.writer);
    const secret = await Secret.read(ctx.db);
    const replicas = await Replicas.open(ctx.db, secret, args);
    const answered = replicas.answer();
    if (answered !== undefined) return answered;
    const base = new Base(ctx.db, secret);
    for (const write of args.writes) base.verify(writer, write.field, write.base);
    const compiled = Compile.of(replicas.record, new Writer(writer), args.writes);
    const merged = compiled.outcome === "merge";
    const hex = new Writer(writer).hex;
    for (const queued of compiled.queued) {
      const record = await ctx.db.insert("records", {
        field: queued.field,
        writer: args.writer,
        hex,
        counter: replicas.record.counter,
        base: queued.base,
        clock: queued.clock,
        merged,
        changes: Bytes.buffer(queued.changes),
        removed: queued.removed,
        ...(queued.fixes === undefined ? {} : { fixes: queued.fixes }),
      });
      await ctx.db.insert("queue", { field: queued.field, record, needs: queued.needs });
    }
    if (compiled.queued.length > 0) await ctx.scheduler.runAfter(0, internal.sequencer.wake, {});
    return await replicas.settle(compiled.outcome, args.effects);
  },
});

/**
 * Settle a record whose handler threw, or that crossed a Convex limit alone: its counter is spent
 * and its receipt answers `outcome` with why, so its replica's later records are admitted in
 * order. Nothing is queued.
 */
export const refuse = mutation({
  args: {
    writer: v.bytes(),
    record: v.bytes(),
    push: envelopeValidator,
    acked: v.number(),
    outcome: v.union(v.literal("rejected"), v.literal("limitExceeded")),
    error: v.optional(errorValidator),
  },
  returns: answerValidator,
  handler: async (ctx, args) => {
    const replicas = await Replicas.open(ctx.db, await Secret.read(ctx.db), args);
    return replicas.answer() ?? (await replicas.settle(args.outcome, undefined, args.error));
  },
});

/** `B` for a mutation no device ran: the field's head, with its hosted writer's queued records. */
export const hosted = query({
  args: { field: v.string(), kind: v.optional(v.any()) },
  returns: baseValidator,
  handler: async (ctx, { field, kind }) => await new Hosted(field, kind).read(ctx.db),
});

/**
 * The write of a mutation no device ran: its compile against the `B` `hosted` handed over, queued
 * under the field's hosted writer.
 */
export const write = mutation({
  args: { field: v.string(), kind: v.optional(v.any()), base: baseValidator, written: v.any() },
  returns: v.union(v.literal("merge"), v.literal("none")),
  handler: async (ctx, { field, kind, base, written }) =>
    await new Hosted(field, kind).write(ctx, base, written),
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
 * Each named field as a hosted read renders it, read through the page that discloses it: the head's
 * seq, its capability for `identity`, and its value (a text's copy, any other kind's state
 * rendered), or `null` for a field with no head. It reads each field's head row, so a page whose
 * run read a field runs again when the field's sequencer moves it.
 */
export const render = query({
  args: { fields: v.array(v.string()), identity: v.optional(v.string()) },
  returns: v.array(
    v.union(v.null(), v.object({ seq: v.number(), cap: v.string(), value: v.any() })),
  ),
  handler: async (ctx, { fields, identity }) => {
    const heads = new Fields(ctx.db);
    const capabilities = await Capabilities.open(ctx.db);
    const render = new Render(ctx.db);
    return await Promise.all(
      fields.map(async (field) => {
        const doc = await heads.row(field);
        if (doc === null) return null;
        return {
          seq: doc.seq,
          cap: capabilities.cap(identity, field, doc.seq),
          value: await render.value(doc),
        };
      }),
    );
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
    const text = doc.kind === undefined || doc.kind.kind === "text";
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
        .withIndex("by_hex_and_counter_and_field", (q) =>
          q.eq("hex", hex).eq("counter", counter).eq("field", field),
        )
        .unique();
      if (record === null || !record.merged) continue;
      const queued = await ctx.db
        .query("queue")
        .withIndex("by_record", (q) => q.eq("record", record._id))
        .first();
      if (queued === null) kept.push(counter);
    }
    return {
      hold,
      seq: doc.seq,
      root: Bytes.buffer(text ? Digest.text(top) : await new Render(ctx.db).root(doc)),
      count: doc.count,
      held: kept,
      capability: { seq: doc.seq, cap: capabilities.cap(identity, field, doc.seq) },
    };
  },
});

/**
 * One answer page of a held snapshot from `after`, and where to go on: a text's leaf pages from
 * scalar `after`, at most `snapshotPages` of them and stopping past `snapshotBytes`; any other
 * kind's canonical ops that build its state (`Unfold`) from op `after`, one entry of them stopping
 * past `snapshotBytes`. A device stages a bounded answer whatever the field's size.
 */
export const read = query({
  args: { ...holdArgs, after: v.number() },
  returns: v.object({ pages: v.array(v.bytes()), next: v.number(), done: v.boolean() }),
  handler: async (ctx, args) => {
    const hold = await new Snapshots(ctx.db).held(args);
    if (hold === null)
      throw new EmbeddedInvariantError("sequencer: a snapshot read after its close");
    const doc = await new Fields(ctx.db).row(hold.field);
    if (doc === null) throw new EmbeddedInvariantError("sequencer: a snapshot of no field");
    if (doc.kind !== undefined && doc.kind.kind !== "text") {
      const ops = new Unfold(await new Render(ctx.db).state(doc, hold.seq)).ops;
      const page: Canon[] = [];
      let bytes = 0;
      for (const canon of ops.slice(args.after)) {
        page.push(canon);
        bytes += Unfold.size(canon);
        if (bytes >= LIMITS.snapshotBytes) break;
      }
      const next = args.after + page.length;
      return {
        pages: [Bytes.buffer(Unfold.page(hold.seq, page))],
        next,
        done: next >= ops.length,
      };
    }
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

/**
 * Start a field of `kind` (a text when absent): its head at seq 0, empty, and the driver row and
 * secret every field shares.
 */
export const create = mutation({
  args: { field: v.string(), kind: v.optional(v.any()) },
  returns: v.null(),
  handler: async (ctx, { field, kind }) => {
    if ((await new Fields(ctx.db).row(field)) !== null) return null;
    const head = {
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
    };
    if (kind === undefined || kind.kind === "text") {
      await ctx.db.insert("heads", {
        ...head,
        spans: { batches: 0, weight: 0, bases: [{ seq: 0, batch: 0 }] },
      });
      await new Spans(ctx.db, field).base(0, 0, "");
    } else {
      const bytes = await new Bases(ctx.db, field, kind).create();
      await ctx.db.insert("heads", {
        ...head,
        kind,
        state: { weight: 0, bases: [{ seq: 0, bytes }], fixed: 0 },
      });
    }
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
    const tree = writes.head(doc);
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
        doc.kind !== undefined && doc.kind.kind !== "text"
          ? await new Render(ctx.db).root(doc)
          : Digest.text(
              doc.top === undefined
                ? undefined
                : { id: Bytes.of(doc.top.id), level: doc.top.level },
            ),
      ),
    };
  },
});

// Convex keeps this module's evaluated context for the next call it serves; the module keeps no
// state.
export const experimental_reuseContext = true;
