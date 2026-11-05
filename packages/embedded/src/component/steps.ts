import { v } from "convex/values";

import { Joins } from "./joins";
import { Meter } from "./meter";
import { Pass } from "./pass";
import { Reset } from "./reset";
import { Collect } from "./sequenced/collect";
import { Stamp } from "./stamp";
import { internalMutation } from "./server";

/** One step of the pass `key` names (`Pass`). */
export const pass = internalMutation({
  args: { key: v.string() },
  returns: v.null(),
  handler: async (ctx, { key }) => {
    if ((await new Stamp(ctx.db).read()) !== "current") return null;
    await new Pass(ctx).run(key, async (work) => {
      if (work.pass === "collect") return (await new Collect(ctx.db).step(work)) ? work : null;
      return (await new Joins(ctx.db).sweep(work.join, new Meter(ctx))) ? work : null;
    });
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

// Convex keeps this module's evaluated context for the next call it serves; the component keeps
// no module state.
export const experimental_reuseContext = true;
