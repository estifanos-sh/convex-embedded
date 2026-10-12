import {
  type GenericDataModel,
  type GenericMutationCtx,
  mutationGeneric,
  queryGeneric,
} from "convex/server";
import { type ObjectType, v } from "convex/values";

import { components } from "../../../../../demos/app/convex/_generated/api";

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
