import { v } from "convex/values";

import { Reference } from "../lib/reference";
import type { internal } from "./_generated/api";
import { Pass } from "./pass";
import { Reaper } from "./reaper";
import { Reset } from "./reset";
import { Collect } from "./sequenced/collect";
import { Receipts } from "./sequenced/receipts";
import { internalMutation } from "./server";
import type { Retired } from "../../../../docs/spec/mutations/admission.yaml";
import type { Gone } from "../../../../docs/spec/sync/keys.yaml";
import type { Folded } from "../../../../docs/spec/sync/reset.md";

export const experimental_reuseContext = true;

/** {@link Retired} */
const RETIRE = Reference.encode<typeof internal.steps.retire>("steps:retire");

/** One step of the pass `marker` holds (`Pass`); {@link Folded}: none once a reset's clearing
 * began, and a step over the rows of a field a slice waits on wakes it, for that field's settle
 * folds nothing more; {@link Gone} */
export const pass = internalMutation({
  get args() {
    return { marker: v.id("passes") };
  },
  get returns() {
    return v.null();
  },
  handler: async (ctx, { marker }) => {
    const reset = await Reset.waiting(ctx.db);
    if (!reset.folds) return null;
    await new Pass(ctx).run(marker, async (taken) => {
      const work = await new Reaper(ctx).pass(taken);
      if (work.pass === "collect" && (work.gone ?? 0) < work.rows.length) return work;
      const left = await new Collect(ctx).step(work);
      const field = reset.waits?.field;
      if (
        work.pass === "collect" &&
        work.rows.some(({ fields }) => field !== undefined && fields.includes(field))
      )
        await Reset.wake(ctx, reset.waits);
      return left;
    });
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
 * {@link Retired}: the receipts of `writer` an acknowledgement through `acked` passed and the one
 * through `after` before it had not, as many a step as its transaction holds, each step past the
 * last its predecessor retired whole.
 */
export const retire = internalMutation({
  get args() {
    return { writer: v.string(), after: v.number(), acked: v.number() };
  },
  get returns() {
    return v.null();
  },
  handler: async (ctx, { writer, after, acked }) => {
    const next = await Receipts.retire(ctx, writer, after, acked);
    if (next !== undefined) await ctx.scheduler.runAfter(0, RETIRE, { writer, after: next, acked });
    return null;
  },
});
