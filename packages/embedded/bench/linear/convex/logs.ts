import { v } from "convex/values";

import { replicated } from "./_embedded/logs";

/** `run`'s rows, printing which watch's arguments ran it. */
export const watched = replicated.query({
  args: { run: v.string(), n: v.number() },
  handler: async (ctx, { run, n }) => {
    console.log("watched", n);
    return await ctx.db
      .query("watch")
      .withIndex("by_run", (q) => q.eq("run", run))
      .collect();
  },
});

/** A row of `run`, printing `mark` through every console method Convex's runtime has. */
export const write = replicated.mutation({
  args: { run: v.string(), mark: v.string() },
  handler: async (ctx, { run, mark }) => {
    console.log("wrote", mark);
    console.info("info", mark);
    console.warn("warn", mark);
    console.error("error", mark);
    console.debug("debug", mark);
    console.trace("traced", mark);
    console.time(mark);
    console.timeLog(mark, "lap");
    console.timeEnd(mark);
    console.timeEnd(mark);
    console.time(`${mark}-twice`);
    console.time(`${mark}-twice`);
    console.timeEnd(`${mark}-twice`);
    await ctx.db.insert("watch", { run, n: -1, body: mark });
    return null;
  },
});

export const experimental_reuseContext = true;
