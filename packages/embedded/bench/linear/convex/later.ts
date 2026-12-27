import { makeFunctionReference } from "convex/server";
import { type GenericId, v } from "convex/values";

import { replicated } from "./_embedded/later";

const edited = makeFunctionReference<
  "mutation",
  { id: GenericId<"titles">; pos: number; remove: number; text: string }
>("titles:edit");

const written = makeFunctionReference<
  "mutation",
  { id: GenericId<"kinds">; field: string; value: unknown }
>("kinds:write");

/** `titles:edit` appending `text` to title `id`, scheduled at once: a device that does not replicate runs it itself. */
export const edit = replicated.mutation({
  args: { id: v.id("titles"), text: v.string() },
  handler: async (ctx, { id, text }) => {
    await ctx.scheduler.runAfter(0, edited, { id, pos: Number.MAX_SAFE_INTEGER, remove: 0, text });
    return null;
  },
});

/** `kinds:write` writing `value` to the field `field` of row `id`, scheduled at once. */
export const put = replicated.mutation({
  args: { id: v.id("kinds"), field: v.string(), value: v.any() },
  handler: async (ctx, args) => {
    await ctx.scheduler.runAfter(0, written, args);
    return null;
  },
});

/** Every scheduled job the device holds, with its state. */
export const jobs = replicated.query({
  args: {},
  handler: async (ctx) => await ctx.db.system.query("_scheduled_functions").collect(),
});

export const experimental_reuseContext = true;
