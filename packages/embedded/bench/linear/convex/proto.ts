import {
  type GenericDataModel,
  type GenericMutationCtx,
  makeFunctionReference,
  mutationGeneric,
  queryGeneric,
} from "convex/server";
import { ConvexError, type ObjectType, v } from "convex/values";

import { components } from "../../../../../demos/app/convex/_generated/api";
import { Meter } from "../../../src/component/meter";
import { decodeRecord } from "../../../src/sequence/op";

// Protocol v19's prototype push path, as an application drives it (model A): the handler reads the
// base the component renders, writes its value, and the component compiles that write against the
// base and merges the device's record or answers Head. The bench app deploys without codegen, so
// its plain functions use the generic builders.

export const create = mutationGeneric({
  args: { field: v.string() },
  handler: (ctx, args) => ctx.runMutation(components.embedded.sequencer.create, args),
});

/** Append `chars` characters in runs of `run` to a field nothing has written yet. */
export const seed = mutationGeneric({
  args: { field: v.string(), chars: v.number(), run: v.number() },
  handler: (ctx, args) => ctx.runMutation(components.embedded.sequencer.seed, args),
});

const keystrokeArgs = {
  field: v.string(),
  writer: v.bytes(),
  base: v.number(),
  record: v.bytes(),
  pos: v.number(),
  remove: v.number(),
  text: v.string(),
  /** The deployment and replica the device's writer derives from (§2.1). */
  deployment: v.string(),
  replica: v.string(),
  /** The newest counter whose answer the device holds: its receipts retire (§P6). */
  acked: v.number(),
  /** The device's merged records the field at `base` lacks, by counter. */
  pending: v.array(v.number()),
  /** `B` as its batch's one `aheads` call read it, while every record before it merged. */
  read: v.optional(v.object({ text: v.string(), token: v.string(), needs: v.number() })),
};
type Keystroke = ObjectType<typeof keystrokeArgs>;

/**
 * The keystroke's handler (model A): it reads `B`, the field at the record's base with the
 * device's merged records still `pending` on top, writes `remove` characters at `pos` replaced by
 * `write(text)`, and the component compiles that against `B`, decides merge, Head or none, and
 * queues the record for its field's sequencer.
 */
/**
 * What a record's push carries of the mutation that ran it, as the bench's device stands in for a
 * replica: its replica and deployment, the record's counter, and the keystroke's arguments.
 */
function envelope(args: Keystroke, functionName: string) {
  return {
    deployment: args.deployment,
    replicaId: args.replica,
    mutationId: decodeRecord(new Uint8Array(args.record)).counter,
    logicalFingerprint: "",
    runtime: "",
    functionName,
    args: { pos: args.pos, remove: args.remove, text: args.text },
    idPaths: null,
    mutationTime: 0,
    randomSeed: new ArrayBuffer(0),
    localSchedules: null,
    uploads: null,
    revisionCheckpoints: null,
    inserts: null,
  };
}

async function keystroke(
  ctx: GenericMutationCtx<GenericDataModel>,
  args: Keystroke,
  write: (text: string) => string,
  functionName: string,
): Promise<unknown> {
  const { field, writer, base, record, pos, remove, text, acked, pending } = args;
  const read =
    args.read ??
    (await ctx.runQuery(components.embedded.sequencer.ahead, { field, writer, base, pending }));
  const chars = Array.from(read.text);
  chars.splice(Math.min(pos, chars.length), remove, write(text));
  return ctx.runMutation(components.embedded.sequencer.enqueue, {
    field,
    writer,
    record,
    push: envelope(args, functionName),
    base: read,
    written: chars.join(""),
    acked,
  });
}

/** One keystroke, written as the device wrote it. */
export const type = mutationGeneric({
  args: keystrokeArgs,
  handler: (ctx, args) => keystroke(ctx, args, (text) => text, "proto:type"),
});

/**
 * The keystroke as a handler that decides for itself: it writes `text` upper-cased, a value the
 * device did not author, so the deployment's compile differs from the record and the run's write
 * stands (Head, finding 4).
 */
export const shout = mutationGeneric({
  args: keystrokeArgs,
  handler: (ctx, args) => keystroke(ctx, args, (text) => text.toUpperCase(), "proto:shout"),
});

/** A keystroke whose handler refuses it: the record settles rejected, and nothing it wrote stays. */
export const fail = mutationGeneric({
  args: keystrokeArgs,
  handler: () => {
    throw new ConvexError({
      code: "EMBEDDED_REJECTED",
      message: "the handler refused this keystroke",
    });
  },
});

const handlers = {
  type: makeFunctionReference<"mutation", Keystroke>("proto:type"),
  shout: makeFunctionReference<"mutation", Keystroke>("proto:shout"),
  fail: makeFunctionReference<"mutation", Keystroke>("proto:fail"),
};

const pushArgs = {
  records: v.array(
    v.object({
      ...keystrokeArgs,
      handler: v.union(v.literal("type"), v.literal("shout"), v.literal("fail")),
    }),
  ),
};

/**
 * One device batch in one call: each record runs its handler once, on the data the records before
 * it left, in a subtransaction of its own (`ctx.runMutation`), so it applies or is refused alone
 * and the batch commits as if they ran back to back. A handler that throws settles its record
 * rejected, which still spends its counter. Each record runs under what the transaction has left,
 * less a refusal's reserve (`Meter.SETTLE`); once that is spent, or a record after the first crosses a
 * Convex limit within it, the call answers the records it ran and the device sends the rest in the
 * next, so a batch splits at a record boundary and never fails whole.
 */
async function batch(
  ctx: GenericMutationCtx<GenericDataModel>,
  records: ObjectType<typeof pushArgs>["records"],
): Promise<unknown[]> {
  const settled: unknown[] = [];
  // The first record runs with the whole budget and reads its own `B`; once it has merged, every
  // later record's `B` comes from one component call, each as it stands once the records before it
  // merged, so a record past the first runs one component call, not two.
  let reads: { text: string; token: string; needs: number }[] = [];
  /** Whether `reads` holds: every record so far merged as authored, and the call read them. */
  let predicted = true;
  const meter = new Meter(ctx);
  for (const [at, { handler, ...keystroke }] of records.entries()) {
    if (at === 1 && predicted) {
      // Held to half of what is left, so the records keep the rest; past it, each reads its own.
      const limits = await meter.residual(Meter.SETTLE);
      const half = Object.fromEntries(
        Object.entries(limits).map(([limit, left]) => [limit, Math.floor(left / 2)]),
      );
      reads = await ctx
        .runQuery(
          components.embedded.sequencer.aheads,
          {
            writer: keystroke.writer,
            records: records
              .slice(1)
              .map(({ field, base, pending, record }) => ({ field, base, pending, record })),
          },
          { transactionLimits: half },
        )
        .catch(() => []);
      predicted = reads.length > 0;
    }
    if (at > 0 && !(await meter.reserve(Meter.SETTLE))) break;
    const read = predicted && at > 0 ? reads[at - 1] : undefined;
    try {
      const answer = (await ctx.runMutation(
        handlers[handler],
        { ...keystroke, ...(read === undefined ? {} : { read }) },
        { transactionLimits: await meter.residual(Meter.SETTLE) },
      )) as { outcome: string };
      predicted &&= answer.outcome === "merge";
      settled.push(answer);
    } catch (error) {
      predicted = false;
      const limit = (await meter.refuse(error))?.data.message;
      if (limit !== undefined && at > 0) break;
      settled.push(
        await ctx.runMutation(components.embedded.sequencer.refuse, {
          field: keystroke.field,
          writer: keystroke.writer,
          record: keystroke.record,
          push: envelope(keystroke, `proto:${handler}`),
          acked: keystroke.acked,
          outcome: limit === undefined ? "rejected" : "limitExceeded",
        }),
      );
    }
  }
  return settled;
}

export const push = mutationGeneric({
  args: pushArgs,
  handler: (ctx, { records }) => batch(ctx, records),
});

/** Documents a `pushUnder` call may read: a refusal's reserve and a few records' pushes. */
const UNDER = (Meter.SETTLE.documentsRead ?? 0) + 160;

/** `push` held to a small read budget, so a batch of more than a few records splits (`proto-split`). */
export const pushUnder = mutationGeneric({
  args: pushArgs,
  handler: (ctx, args) =>
    ctx.runMutation(makeFunctionReference<"mutation", typeof args, unknown[]>("proto:push"), args, {
      transactionLimits: { documentsRead: UNDER },
    }),
});

/** The platform floor (`proto-floor`): a mutation that does nothing. */
export const floorEmpty = mutationGeneric({ args: {}, handler: () => null });

/** The platform floor: `depth` nested `ctx.runMutation` calls of `floorEmpty`, one after another. */
export const floorNested = mutationGeneric({
  args: { depth: v.number() },
  handler: async (ctx, { depth }) => {
    for (let at = 0; at < depth; at += 1)
      await ctx.runMutation(makeFunctionReference<"mutation">("proto:floorEmpty"), {});
    return null;
  },
});

/** The platform floor: one row written, as small as a write is. */
export const floorWrite = mutationGeneric({
  args: { n: v.number() },
  handler: async (ctx, { n }) => {
    await ctx.db.insert("floor", { n });
    return null;
  },
});

/** The platform floor: the newest row, which a second client's subscription watches. */
export const floorLatest = queryGeneric({
  args: {},
  handler: async (ctx) => {
    const row = await ctx.db.query("floor").order("desc").first();
    return typeof row?.["n"] === "number" ? row["n"] : null;
  },
});

export const stats = queryGeneric({
  args: { field: v.string() },
  handler: (ctx, args) => ctx.runQuery(components.embedded.sequencer.stats, args),
});

const capability = { seq: v.number(), cap: v.optional(v.string()) };

/** What a page that read the field discloses of it: the bench's devices are signed out. */
export const disclose = queryGeneric({
  args: { field: v.string() },
  handler: (ctx, args) => ctx.runQuery(components.embedded.sequencer.disclose, args),
});

export const feed = queryGeneric({
  args: { field: v.string(), after: v.number(), limit: v.number(), ...capability },
  handler: (ctx, args) => ctx.runQuery(components.embedded.sequencer.feed, args),
});

export const open = mutationGeneric({
  args: { field: v.string(), writer: v.bytes(), pending: v.array(v.number()), ...capability },
  handler: (ctx, args) => ctx.runMutation(components.embedded.sequencer.open, args),
});

export const read = queryGeneric({
  args: { hold: v.string(), after: v.number(), cap: v.optional(v.string()) },
  handler: (ctx, args) => ctx.runQuery(components.embedded.sequencer.read, args),
});

export const close = mutationGeneric({
  args: { hold: v.string(), cap: v.optional(v.string()) },
  handler: (ctx, args) => ctx.runMutation(components.embedded.sequencer.close, args),
});
