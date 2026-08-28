import { paginationOptsValidator } from "convex/server";
import { type Infer, v } from "convex/values";

import { components } from "./_generated/api.d";
import { remote } from "./embedded";

export const revValidator = v.object({
  revId: v.string(),
  groupId: v.string(),
  table: v.string(),
  rowId: v.id("documents"),
  origin: v.union(
    v.literal("savepoint"),
    v.literal("conflict"),
    v.literal("rejected"),
    v.literal("displaced"),
    v.literal("delete"),
  ),
  status: v.union(v.literal("active"), v.literal("retained")),
  parentRevId: v.optional(v.string()),
  createdAt: v.number(),
  deleted: v.boolean(),
  value: v.optional(v.any()),
  crdt: v.array(
    v.object({
      field: v.string(),
      kind: v.union(v.literal("text"), v.literal("count"), v.literal("loro"), v.literal("set")),
      hash: v.string(),
    }),
  ),
});

export const create = remote.mutation({
  args: { id: v.id("documents") },
  returns: revValidator,
  handler: async (ctx, args) => {
    const document = await ctx.db.get(args.id);
    if (!document) throw new Error("Document not found.");
    const { _id, _creationTime, ...value } = document;
    return (await ctx.runMutation(components.embedded.rev.create, {
      table: "documents",
      rowId: args.id,
      value,
      deleted: false,
    })) as Infer<typeof revValidator>;
  },
});

export const get = remote.query({
  args: { id: v.id("documents"), revId: v.string() },
  returns: v.union(revValidator, v.null()),
  handler: async (ctx, args) => {
    return (await ctx.runQuery(components.embedded.rev.get, {
      table: "documents",
      rowId: args.id,
      revId: args.revId,
    })) as Infer<typeof revValidator> | null;
  },
});

const whereValidator = v.object({
  id: v.optional(v.id("documents")),
  origin: v.optional(
    v.union(
      v.literal("savepoint"),
      v.literal("conflict"),
      v.literal("rejected"),
      v.literal("displaced"),
      v.literal("delete"),
    ),
  ),
  status: v.optional(v.union(v.literal("active"), v.literal("retained"))),
  createdBefore: v.optional(v.number()),
});

export const list = remote.query({
  args: { where: v.optional(whereValidator), paginationOpts: paginationOptsValidator },
  returns: v.any(),
  handler: async (ctx, args) => {
    const { id, ...where } = args.where ?? {};
    return await ctx.runQuery(components.embedded.rev.list, {
      where: { table: "documents", ...where, ...(id === undefined ? {} : { rowId: id }) },
      paginationOpts: args.paginationOpts,
    });
  },
});

// A remote handler's `ctx.db.get` yields only plain columns, so a hosted facade can never return
// `title` or `body`. Read those back through a replicated query once the restore has settled.
const restoredDocumentValidator = v.object({
  _creationTime: v.number(),
  _id: v.id("documents"),
  slug: v.string(),
  updatedAt: v.number(),
});

export const restore = remote.mutation({
  args: { id: v.id("documents"), revId: v.string() },
  returns: v.object({ document: restoredDocumentValidator, rev: revValidator }),
  handler: async (ctx, args) => {
    if (!(await ctx.db.get(args.id))) throw new Error("Document not found.");
    const rev = await ctx.runMutation(components.embedded.rev.restore, {
      table: "documents",
      rowId: args.id,
      revId: args.revId,
    });
    if (rev.deleted) throw new Error("Deleted document revisions are not restorable here.");
    await ctx.db.replace(args.id, rev.value as never);
    const document = await ctx.db.get(args.id);
    if (!document) throw new Error("Document not found after restore.");
    return {
      document,
      rev: rev as Infer<typeof revValidator>,
    };
  },
});

export const remove = remote.mutation({
  args: { id: v.id("documents"), revId: v.string(), numItems: v.number() },
  returns: v.object({ deleted: v.number(), isDone: v.boolean() }),
  handler: async (ctx, args) => {
    return await ctx.runMutation(components.embedded.rev.remove, {
      table: "documents",
      rowId: args.id,
      revId: args.revId,
      numItems: args.numItems,
    });
  },
});
