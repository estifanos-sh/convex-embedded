import { v } from "convex/values";

import { internal } from "./_generated/api";
import { FAN_ROWS, Fan, changedRowValidator, fanCursorValidator } from "./fan";
import { Pages, pageInputValidator, pageValidator, scopeValidator } from "./pages";
import { internalMutation, mutation, query } from "./server";

/** A re-run mutation reads and writes at most this many pages. */
const MAX_PAGES = 6;

const pageDocument = v.object({
  _id: v.id("pages"),
  _creationTime: v.number(),
  ...pageValidator.fields,
});

export const read = query({
  args: { ...scopeValidator, pageIds: v.array(v.id("pages")) },
  returns: v.array(v.union(pageDocument, v.null())),
  handler: async (ctx, { pageIds, ...scope }) => {
    if (pageIds.length > MAX_PAGES) throw new Error("An embedded page read names too many pages.");
    return await new Pages(ctx).read(scope, pageIds);
  },
});

export const inbox = query({
  args: scopeValidator,
  returns: v.array(v.id("pages")),
  handler: async (ctx, scope) => await new Pages(ctx).inbox(scope),
});

export const write = mutation({
  args: {
    ...scopeValidator,
    replaces: v.optional(v.id("pages")),
    pages: v.array(pageInputValidator),
  },
  returns: v.array(v.id("pages")),
  handler: async (ctx, { replaces, pages, ...scope }) =>
    await new Pages(ctx).write(scope, replaces, pages),
});

export const close = mutation({
  args: { ...scopeValidator, pageId: v.id("pages") },
  returns: v.boolean(),
  handler: async (ctx, { pageId, ...scope }) => await new Pages(ctx).delete(scope, pageId),
});

/**
 * The rows a replicated mutation wrote, handed to the fan: one job per `FAN_ROWS`, scheduled
 * without reading or writing a document, so the write takes on no contention here.
 */
export const changed = mutation({
  args: { rows: v.array(changedRowValidator) },
  returns: v.null(),
  handler: async (ctx, { rows }) => {
    for (let start = 0; start < rows.length; start += FAN_ROWS) {
      await ctx.scheduler.runAfter(0, internal.rows.fan, {
        rows: rows.slice(start, start + FAN_ROWS),
      });
    }
    return null;
  },
});

/** Dirties the pages the rows reach, and schedules the rest once its budget is spent. */
export const fan = internalMutation({
  args: { rows: v.array(changedRowValidator), at: v.optional(fanCursorValidator) },
  returns: v.null(),
  handler: async (ctx, { rows, at }) => {
    const rest = await new Fan(ctx).run(rows, at);
    if (rest !== null) {
      await ctx.scheduler.runAfter(0, internal.rows.fan, {
        rows: rows.slice(rest.row),
        at: { ...rest, row: 0 },
      });
    }
    return null;
  },
});
