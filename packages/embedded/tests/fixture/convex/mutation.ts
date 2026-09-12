import { paginationOptsValidator } from "convex/server";
import { v } from "convex/values";

import { components } from "./_generated/api";
import { remote } from "./embedded";

const deleteResultValidator = v.object({ deleted: v.number(), isDone: v.boolean() });

export const list = remote.query({
  args: {
    identityKey: v.string(),
    replicaId: v.string(),
    paginationOpts: v.optional(paginationOptsValidator),
  },
  returns: v.any(),
  handler: async (ctx, args) =>
    await ctx.runQuery(components.embedded.mutation.read as any, {
      identity: { identityKey: args.identityKey },
      replicaId: args.replicaId,
      paginationOpts: args.paginationOpts ?? { cursor: null, numItems: 100 },
    }),
});

export const remove = remote.mutation({
  args: {
    identityKey: v.string(),
    replicaId: v.string(),
    numItems: v.number(),
  },
  returns: deleteResultValidator,
  handler: async (ctx, args) =>
    await ctx.runMutation(components.embedded.mutation.delete as any, {
      identity: { identityKey: args.identityKey },
      replicaId: args.replicaId,
      numItems: args.numItems,
    }),
});
