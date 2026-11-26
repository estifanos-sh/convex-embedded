import { v } from "convex/values";

import { Pass } from "./pass";
import { Reset } from "./reset";
import { Collect } from "./sequenced/collect";
import { Stamp } from "./stamp";
import { internalMutation } from "./server";

/** One step of the pass `marker` holds (`Pass`). */
export const pass = internalMutation({
  args: { marker: v.id("passes") },
  returns: v.null(),
  handler: async (ctx, { marker }) => {
    if ((await new Stamp(ctx.db).read()) !== "current") return null;
    await new Pass(ctx).run(marker, (work) => new Collect(ctx).step(work));
    return null;
  },
});

/** One slice of the reset (`Reset`). */
export const reset = internalMutation({
  args: { stamp: v.id("contracts"), slice: v.number() },
  returns: v.null(),
  handler: async (ctx, { stamp, slice }) => {
    await new Reset(ctx).step(stamp, slice);
    return null;
  },
});
