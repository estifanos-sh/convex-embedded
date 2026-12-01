import { v } from "convex/values";

import { Reference } from "../lib/reference";
import type { internal } from "./_generated/api";
import { Pass } from "./pass";
import { Reset } from "./reset";
import { Collect } from "./sequenced/collect";
import { Receipts } from "./sequenced/receipts";
import { Stamp } from "./stamp";
import { internalMutation } from "./server";
import type { Retired } from "../../../../docs/spec/mutations/admission.yaml";
import type { Sealed } from "../../../../docs/spec/sync/reclaim.yaml";

export const experimental_reuseContext = true;

/** {@link Retired} */
const RETIRE = Reference.encode<typeof internal.steps.retire>("steps:retire");

/** One step of the pass `marker` holds (`Pass`). */
export const pass = internalMutation({
  get args() {
    return { marker: v.id("passes") };
  },
  get returns() {
    return v.null();
  },
  handler: async (ctx, { marker }) => {
    if ((await new Stamp(ctx.db).read()) !== "current") return null;
    await new Pass(ctx).run(marker, (work) => new Collect(ctx).step(work));
    return null;
  },
});

/** One slice of the reset (`Reset`). */
export const reset = internalMutation({
  get args() {
    return { stamp: v.id("contracts"), slice: v.number() };
  },
  get returns() {
    return v.null();
  },
  handler: async (ctx, { stamp, slice }) => {
    await new Reset(ctx).step(stamp, slice);
    return null;
  },
});

/**
 * {@link Retired}: the receipts of `writer` an acknowledgement through `acked` passed; a `sealed`
 * writer's, which no push of it follows, step after step until none is left ({@link Sealed}).
 */
export const retire = internalMutation({
  get args() {
    return { writer: v.string(), acked: v.number(), sealed: v.optional(v.boolean()) };
  },
  get returns() {
    return v.null();
  },
  handler: async (ctx, { writer, acked, sealed }) => {
    const more = await Receipts.retire(ctx.db, writer, acked);
    if (more && sealed === true) await ctx.scheduler.runAfter(0, RETIRE, { writer, acked, sealed });
    return null;
  },
});
