import { type GenericId, v } from "convex/values";
import { internal } from "./_generated/api";
import { replicated } from "./embedded";
import { read as readTime } from "./time";

export const append = replicated.mutation({
  args: { id: v.id("documents") },
  returns: v.id("_scheduled_functions"),
  handler: async (ctx, args): Promise<GenericId<"_scheduled_functions">> => {
    return await ctx.scheduler.runAfter(0, internal.schedule.scheduledAppend, { id: args.id });
  },
});

export const appendAfter = replicated.mutation({
  args: { id: v.id("documents"), delayMs: v.number() },
  returns: v.id("_scheduled_functions"),
  handler: async (ctx, args): Promise<GenericId<"_scheduled_functions">> => {
    return await ctx.scheduler.runAfter(args.delayMs, internal.schedule.scheduledAppend, {
      id: args.id,
    });
  },
});

export const cancel = replicated.mutation({
  args: { scheduleId: v.id("_scheduled_functions") },
  returns: v.null(),
  handler: async (ctx, args) => {
    await ctx.scheduler.cancel(args.scheduleId);
    return null;
  },
});

export const scheduledAppend = replicated.internalMutation({
  args: { id: v.id("documents") },
  returns: v.null(),
  handler: async (ctx, args) => {
    const document = await ctx.db.get(args.id);
    if (!document) return null;
    await ctx.db.patch(args.id, { slug: `${document.slug}!`, updatedAt: readTime() });
    return null;
  },
});

export const retitle = replicated.mutation({
  args: { id: v.id("documents") },
  returns: v.id("_scheduled_functions"),
  handler: async (ctx, args): Promise<GenericId<"_scheduled_functions">> => {
    return await ctx.scheduler.runAfter(0, internal.schedule.scheduledRetitle, args);
  },
});

/** A scheduled run edits the title as the field epoch's hosted writer. */
export const scheduledRetitle = replicated.internalMutation({
  args: { id: v.id("documents") },
  returns: v.null(),
  handler: async (ctx, args) => {
    if (!(await ctx.db.get(args.id))) return null;
    await ctx.db.field("documents", args.id, "title").insert({ at: { type: "start" }, text: "!" });
    return null;
  },
});
