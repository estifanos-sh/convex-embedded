import { mutationGeneric, queryGeneric } from "convex/server";
import { v } from "convex/values";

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

const keystroke = {
  field: v.string(),
  writer: v.bytes(),
  base: v.number(),
  record: v.bytes(),
  pos: v.number(),
  remove: v.number(),
  text: v.string(),
};

/** One keystroke: `remove` characters at `pos` replaced by `text`, as the device's handler did. */
export const type = mutationGeneric({
  args: keystroke,
  handler: async (ctx, { field, writer, base, record, pos, remove, text }) => {
    const read = await ctx.runQuery(components.embedded.proto.prepare, { field, writer, base });
    const chars = Array.from(read.text);
    chars.splice(Math.min(pos, chars.length), remove, text);
    return ctx.runMutation(components.embedded.proto.commit, {
      field,
      writer,
      record,
      base: read.text,
      seq: read.seq,
      digest: read.digest,
      branch: read.branch,
      written: chars.join(""),
    });
  },
});

/**
 * The keystroke as a handler that decides for itself: it writes `text` upper-cased, a value the
 * device did not author, so the deployment's compile differs from the record and the run's write
 * stands (Head, finding 4).
 */
export const shout = mutationGeneric({
  args: keystroke,
  handler: async (ctx, { field, writer, base, record, pos, remove, text }) => {
    const read = await ctx.runQuery(components.embedded.proto.prepare, { field, writer, base });
    const chars = Array.from(read.text);
    chars.splice(Math.min(pos, chars.length), remove, text.toUpperCase());
    return ctx.runMutation(components.embedded.proto.commit, {
      field,
      writer,
      record,
      base: read.text,
      seq: read.seq,
      digest: read.digest,
      branch: read.branch,
      written: chars.join(""),
    });
  },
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
  args: { field: v.string() },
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
