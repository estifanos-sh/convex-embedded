import { docField } from "@estifanos-sh/convex-embedded/server";
import { v } from "convex/values";

import {
  editResultValidator,
  editValidator,
  Script,
} from "../../../../../../demos/app/convex/lib/edits";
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

/** Runs one script of body edits as one group, and returns what each edit returned. */
export const editBody = replicated.mutation({
  merge: { documents: [] },
  args: { id: v.id("documents"), edits: v.array(editValidator) },
  returns: v.array(editResultValidator),
  handler: async (ctx, { id, edits }) =>
    await new Script(ctx.db.field("documents", id, "body")).run(edits),
});

export const bodyRefuse = replicated.mutation({
  merge: { documents: [] },
  args: { id: v.id("documents"), edits: v.array(editValidator) },
  returns: v.null(),
  handler: async (ctx, { id, edits }) => {
    await new Script(ctx.db.field("documents", id, "body")).run(edits);
    throw new Error("paged rollback probe");
  },
});
