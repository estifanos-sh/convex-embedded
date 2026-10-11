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

/** One keystroke: `remove` characters at `pos` replaced by `text`, as the device's handler did. */
export const type = mutationGeneric({
  args: {
    field: v.string(),
    writer: v.bytes(),
    base: v.number(),
    record: v.bytes(),
    pos: v.number(),
    remove: v.number(),
    text: v.string(),
  },
  handler: async (ctx, { field, writer, base, record, pos, remove, text }) => {
    const read = await ctx.runQuery(components.embedded.proto.prepare, { field, writer, base });
    const chars = Array.from(read);
    const at = Math.min(pos, chars.length);
    chars.splice(at, remove, text);
    const written = chars.join("");
    return ctx.runMutation(components.embedded.proto.commit, { field, writer, record, written });
  },
});

export const feed = queryGeneric({
  args: { field: v.string(), after: v.number(), limit: v.number() },
  handler: (ctx, args) => ctx.runQuery(components.embedded.proto.feed, args),
});

export const snapshot = queryGeneric({
  args: { field: v.string() },
  handler: (ctx, args) => ctx.runQuery(components.embedded.proto.snapshot, args),
});
