import { v } from "convex/values";

import { Pages, pageInputValidator, pageValidator, scopeValidator } from "./pages";
import { mutation, query } from "./server";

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
