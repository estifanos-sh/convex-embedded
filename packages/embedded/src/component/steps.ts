import { v } from "convex/values";

import { Pass } from "./pass";
import { Reset } from "./reset";
import { Collect } from "./sequenced/collect";
import { Receipts } from "./sequenced/receipts";
import { Stamp } from "./stamp";
import { internalMutation } from "./server";
import type { Retired } from "../../../../docs/spec/mutations/admission.yaml";

export const experimental_reuseContext = true;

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

/** {@link Retired}: the receipts of `writer` an acknowledgement through `acked` passed. */
export const retire = internalMutation({
  get args() {
    return { writer: v.string(), acked: v.number() };
  },
  get returns() {
    return v.null();
  },
  handler: async (ctx, { writer, acked }) => {
    await Receipts.retire(ctx.db, writer, acked);
    return null;
  },
});
