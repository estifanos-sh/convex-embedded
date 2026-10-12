import {
  type GenericDataModel,
  type GenericMutationCtx,
  makeFunctionReference,
  mutationGeneric,
  queryGeneric,
} from "convex/server";
import { ConvexError, type ObjectType, v } from "convex/values";

import { components } from "../../../../../demos/app/convex/_generated/api";
import { Budget } from "../../../src/server/budget";

// Protocol v19's prototype push path, as an application drives it (model A): the handler reads the
// base the component renders, writes its value, and the component compiles that write against the
// base and merges the device's record or answers Head. The bench app deploys without codegen, so
// its plain functions use the generic builders.

export const create = mutationGeneric({
  args: { field: v.string() },
  handler: (ctx, args) => ctx.runMutation(components.embedded.proto.create, args),
});

/** Append `chars` characters in runs of `run` to a field nothing has written yet. */
export const seed = mutationGeneric({
  args: { field: v.string(), chars: v.number(), run: v.number() },
  handler: (ctx, args) => ctx.runMutation(components.embedded.proto.seed, args),
});

const keystrokeArgs = {
  field: v.string(),
  writer: v.bytes(),
  base: v.number(),
  record: v.bytes(),
  pos: v.number(),
  remove: v.number(),
  text: v.string(),
  /** The newest counter whose answer the device holds: its receipts retire (§P6). */
  acked: v.number(),
  /** The device's merged records the field at `base` lacks, by counter. */
  pending: v.array(v.number()),
};
type Keystroke = ObjectType<typeof keystrokeArgs>;

/**
 * The keystroke's handler (model A): it reads `B`, the field at the record's base with the
 * device's merged records still `pending` on top, writes `remove` characters at `pos` replaced by
 * `write(text)`, and the component compiles that against `B`, decides merge, Head or none, and
 * queues the record for its field's sequencer.
 */
async function keystroke(
  ctx: GenericMutationCtx<GenericDataModel>,
  args: Keystroke,
  write: (text: string) => string,
): Promise<unknown> {
  const { field, writer, base, record, pos, remove, text, acked, pending } = args;
  const read = await ctx.runQuery(components.embedded.proto.ahead, {
    field,
    writer,
    base,
    pending,
  });
  const chars = Array.from(read.text);
  chars.splice(Math.min(pos, chars.length), remove, write(text));
  return ctx.runMutation(components.embedded.proto.enqueue, {
    field,
    writer,
    record,
    base: read.text,
    digest: read.digest,
    written: chars.join(""),
    acked,
    needs: read.needs,
  });
}

/** One keystroke, written as the device wrote it. */
export const type = mutationGeneric({
  args: keystrokeArgs,
  handler: (ctx, args) => keystroke(ctx, args, (text) => text),
});

/**
 * The keystroke as a handler that decides for itself: it writes `text` upper-cased, a value the
 * device did not author, so the deployment's compile differs from the record and the run's write
 * stands (Head, finding 4).
 */
export const shout = mutationGeneric({
  args: keystrokeArgs,
  handler: (ctx, args) => keystroke(ctx, args, (text) => text.toUpperCase()),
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
 * less a refusal's reserve (`Budget`); once that is spent, or a record after the first crosses a
 * Convex limit within it, the call answers the records it ran and the device sends the rest in the
 * next, so a batch splits at a record boundary and never fails whole.
 */
async function batch(
  ctx: GenericMutationCtx<GenericDataModel>,
  records: ObjectType<typeof pushArgs>["records"],
): Promise<unknown[]> {
  const settled: unknown[] = [];
  for (const [at, { handler, ...keystroke }] of records.entries()) {
    const metrics = await ctx.meta.getTransactionMetrics();
    if (at > 0 && Budget.spent(metrics)) break;
    try {
      settled.push(
        await ctx.runMutation(handlers[handler], keystroke, {
          transactionLimits: Budget.nested(metrics),
        }),
      );
    } catch (error) {
      const limit = await Budget.refused(ctx.meta, error);
      if (limit !== undefined && at > 0) break;
      settled.push(
        await ctx.runMutation(components.embedded.proto.refuse, {
          field: keystroke.field,
          writer: keystroke.writer,
          record: keystroke.record,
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
const UNDER = Budget.RESERVE.documentsRead + 48;

/** `push` held to a small read budget, so a batch of more than a few records splits (`proto-split`). */
export const pushUnder = mutationGeneric({
  args: pushArgs,
  handler: (ctx, args) =>
    ctx.runMutation(makeFunctionReference<"mutation", typeof args, unknown[]>("proto:push"), args, {
      transactionLimits: { documentsRead: UNDER },
    }),
});

export const stats = queryGeneric({
  args: { field: v.string() },
  handler: (ctx, args) => ctx.runQuery(components.embedded.proto.stats, args),
});

export const feed = queryGeneric({
  args: { field: v.string(), after: v.number(), limit: v.number() },
  handler: (ctx, args) => ctx.runQuery(components.embedded.proto.feed, args),
});

export const open = mutationGeneric({
  args: { field: v.string(), writer: v.bytes(), pending: v.array(v.number()) },
  handler: (ctx, args) => ctx.runMutation(components.embedded.proto.open, args),
});

export const read = queryGeneric({
  args: { hold: v.string(), after: v.number() },
  handler: (ctx, args) => ctx.runQuery(components.embedded.proto.read, args),
});

export const close = mutationGeneric({
  args: { hold: v.string() },
  handler: (ctx, args) => ctx.runMutation(components.embedded.proto.close, args),
});
