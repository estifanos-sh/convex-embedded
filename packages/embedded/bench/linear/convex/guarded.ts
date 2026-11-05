import { ConvexError, v } from "convex/values";
import type { GenericQueryCtx, GenericDataModel } from "convex/server";

import { replicated } from "./_embedded/guarded";

const subject = async (ctx: Pick<GenericQueryCtx<GenericDataModel>, "auth">): Promise<string> => {
  const identity = await ctx.auth.getUserIdentity();
  if (identity === null) throw new ConvexError({ code: "SIGNED_OUT" });
  return identity.subject;
};

export const create = replicated.mutation({
  args: {},
  handler: async (ctx) =>
    await ctx.db.insert("notes", {
      body: { text: "", marks: [] },
      plain: "",
      doc: {},
      run: await subject(ctx),
    }),
});

export const read = replicated.query({
  args: { id: v.id("notes") },
  handler: async (ctx, { id }) => {
    const note = await ctx.db.get(id);
    if (note?.run !== (await subject(ctx))) throw new ConvexError({ code: "FORBIDDEN" });
    return note;
  },
});

export const hidden = replicated.query({
  args: { id: v.id("notes") },
  handler: async (ctx, { id }) => {
    const note = await ctx.db.get(id);
    return note?.run === (await subject(ctx)) ? note : null;
  },
});

export const set = replicated.mutation({
  args: { id: v.id("notes"), plain: v.string() },
  handler: async (ctx, { id, plain }) => {
    const note = await ctx.db.get(id);
    if (note?.run !== (await subject(ctx))) throw new ConvexError({ code: "FORBIDDEN" });
    await ctx.db.patch(id, { plain });
    return null;
  },
});

export const give = replicated.mutation({
  args: { id: v.id("notes"), to: v.string() },
  handler: async (ctx, { id, to }) => {
    const note = await ctx.db.get(id);
    if (note?.run !== (await subject(ctx))) throw new ConvexError({ code: "FORBIDDEN" });
    await ctx.db.patch(id, { run: to });
    return null;
  },
});

export const short = replicated.mutation({
  args: { id: v.id("notes"), plain: v.string() },
  handler: async (ctx, { id, plain }) => {
    const note = await ctx.db.get(id);
    if (note?.run !== (await subject(ctx))) throw new ConvexError({ code: "FORBIDDEN" });
    if (plain.includes("evil")) throw new ConvexError({ code: "POLICY" });
    await ctx.db.patch(id, { plain });
    return null;
  },
});

export const experimental_reuseContext = true;
