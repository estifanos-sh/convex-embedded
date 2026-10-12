import { v } from "convex/values";

import { Diff } from "../sequence/proto/diff";
import { Writer } from "../sequence/proto/id";
import { Record } from "../sequence/proto/op";
import { Push } from "../sequence/proto/push";
import { internal } from "./_generated/api";
import { mutation, query } from "./server";
import { answerValidator, baseValidator, type Based } from "./sequenced/answers";
import { Base, type Batched } from "./sequenced/base";
import { Bytes } from "./sequenced/bytes";
import { envelopeValidator } from "./sequenced/claim";
import { Hosted } from "./sequenced/hosted";
import { Replicas } from "./sequenced/replicas";
import { Secret } from "./sequenced/secret";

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
    await ctx.scheduler.runAfter(0, internal.driver.wake, {});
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

// Convex keeps this module's evaluated context for the next call it serves; the module keeps no
// state.
export const experimental_reuseContext = true;
