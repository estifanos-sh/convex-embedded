import { v } from "convex/values";

import { Collection } from "./collection";
import { Joins } from "./joins";
import { Meter } from "./meter";
import { Pages } from "./pages";
import { Pass } from "./pass";
import { handedValidator, Reset } from "./reset";
import { Audit } from "./sequenced/audit";
import { handlesValidator } from "./sequenced/handles";
import { Stamp } from "./stamp";
import { internalMutation } from "./server";

/** One step of the pass `key` names (`Pass`). */
export const pass = internalMutation({
  args: { key: v.string() },
  returns: v.null(),
  handler: async (ctx, { key }) => {
    if ((await new Stamp(ctx.db).read()) !== "current") return null;
    await new Pass(ctx).run(key, async (work) => {
      switch (work.pass) {
        case "prune":
          return (await new Pages(ctx).forget(new Meter(ctx), work.pageId)) ? work : null;
        case "release":
          return (await new Collection(ctx).run(work.selection)) ? work : null;
        case "sweep":
          return (await new Joins(ctx.db).sweep(work.join, new Meter(ctx))) ? work : null;
        case "audit":
          return await new Audit(ctx).step(work);
      }
    });
    return null;
  },
});

/** One slice of the reset (`Reset`). */
export const reset = internalMutation({
  args: {
    stamp: v.id("contracts"),
    slice: v.number(),
    handles: v.optional(handlesValidator),
    handed: v.optional(handedValidator),
  },
  returns: v.null(),
  handler: async (ctx, { stamp, slice, handles, handed }) => {
    await new Reset(ctx, handles).step(stamp, slice, handed);
    return null;
  },
});

// Convex keeps this module's evaluated context for the next call it serves; the component keeps
// no module state.
export const experimental_reuseContext = true;
