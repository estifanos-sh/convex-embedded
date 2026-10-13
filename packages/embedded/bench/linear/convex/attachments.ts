import { v } from "convex/values";

import { replicated } from "./embedded";

/** Row `n` of `run`, naming `file` when it is given. */
export const attach = replicated.mutation({
  args: { run: v.string(), n: v.number(), file: v.optional(v.id("_storage")) },
  handler: async (ctx, { run, n, file }) => {
    await ctx.db.insert("attachments", { run, n, ...(file === undefined ? {} : { file }) });
    return null;
  },
});

/** The rows of `run`, by `n`, each with what `_storage` holds of its file. */
export const list = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const rows = await ctx.db
      .query("attachments")
      .withIndex("by_run", (q) => q.eq("run", run))
      .collect();
    return await Promise.all(
      rows.map(async ({ n, file }) => {
        const stored = file === undefined ? null : await ctx.db.system.get("_storage", file);
        return {
          n,
          file: file ?? null,
          sha256: stored?.sha256 ?? null,
          size: stored?.size ?? null,
        };
      }),
    );
  },
});

/** Each file of `run` and a URL for its bytes, by `n`. */
export const urls = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const rows = await ctx.db
      .query("attachments")
      .withIndex("by_run", (q) => q.eq("run", run))
      .collect();
    return await Promise.all(
      rows.flatMap(({ n, file }) =>
        file === undefined ? [] : [ctx.storage.getUrl(file).then((url) => ({ n, url }))],
      ),
    );
  },
});
