import { docField } from "@estifanos-sh/convex-embedded/server";
import { v } from "convex/values";

import { replicated } from "./embedded";
const capability = v.object({
  kind: v.literal("docField"),
  table: v.string(),
  rowId: v.string(),
  field: v.string(),
});

export const create = replicated.mutation({
  args: { title: v.string() },
  returns: v.id("documents"),
  handler: (ctx, args) => ctx.db.insert("documents", args),
});

export const get = replicated.query({
  args: { id: v.id("documents") },
  returns: v.union(
    v.null(),
    v.object({
      _id: v.id("documents"),
      _creationTime: v.number(),
      title: v.string(),
      body: capability,
    }),
  ),
  handler: async (ctx, { id }) => {
    const row = await ctx.db.get("documents", id);
    return row === null ? null : { ...row };
  },
});

export const body = replicated.query({
  merge: { documents: [] },
  args: { id: v.id("documents") },
  returns: capability,
  handler: (_ctx, { id }) => docField("documents", id, "body"),
});

export const updateBody = replicated.mutation({
  merge: { documents: [] },
  args: { id: v.id("documents"), update: v.bytes() },
  returns: v.null(),
  handler: async (ctx, { id, update }) => {
    await ctx.db.field.merge("documents", id, "body", { update });
    return null;
  },
});

export const bodyRefuse = replicated.mutation({
  merge: { documents: [] },
  args: { id: v.id("documents"), update: v.bytes() },
  returns: v.null(),
  handler: async (ctx, { id, update }) => {
    await ctx.db.field.merge("documents", id, "body", { update });
    throw new Error("paged rollback probe");
  },
});
