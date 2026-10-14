import { queryGeneric } from "convex/server";
import { v } from "convex/values";

/** How many files the deployment stores under each digest, base64 as `_storage` keeps it. */
export const copies = queryGeneric({
  args: { sha256: v.array(v.string()) },
  handler: async (ctx, { sha256 }) => {
    const files = await ctx.db.system.query("_storage").collect();
    return sha256.map((digest) => files.filter((file) => file.sha256 === digest).length);
  },
});
