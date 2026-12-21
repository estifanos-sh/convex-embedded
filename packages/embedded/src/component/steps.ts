import { v } from "convex/values";

import { Reference } from "../lib/reference";
import type { internal } from "./_generated/api";
import { Pass } from "./pass";
import { Reaper } from "./reaper";
import { Reset } from "./reset";
import { Retirement } from "./retirement";
import { Collect } from "./sequenced/collect";
import { Receipts } from "./sequenced/receipts";
import { Replicas } from "./sequenced/replicas";
import { internalMutation } from "./server";
import type { Retired } from "../../../../docs/spec/mutations/admission.yaml";
import type { Gone } from "../../../../docs/spec/sync/keys.yaml";
import type { Folded } from "../../../../docs/spec/sync/reset.md";

export const experimental_reuseContext = true;

/** docs/spec/sync/retention.yaml, Retired */
const RELEASE = Reference.encode<typeof internal.steps.release>("steps:release");

/** {@link Retired} */
const RETIRE = Reference.encode<typeof internal.steps.retire>("steps:retire");

/** {@link Folded}, {@link Gone}; docs/spec/sync/retention.yaml, Logged */
export const pass = internalMutation({
  get args() {
    return { marker: v.id("passes") };
  },
  get returns() {
    return v.null();
  },
  handler: async (ctx, { marker }) => {
    const reset = await Reset.waiting(ctx.db);
    // docs/spec/sync/reset.md, Passes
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

/** docs/spec/sync/reset.md, Slices */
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

/** {@link Retired} */
export const retire = internalMutation({
  get args() {
    return { writer: v.string(), after: v.number() };
  },
  get returns() {
    return v.null();
  },
  handler: async (ctx, { writer, after }) => {
    const row = await Replicas.row(ctx.db, writer);
    if (row === null) return null;
    const next = await Receipts.collect(ctx, writer, after, row.acked ?? -1);
    if (next !== undefined) await ctx.scheduler.runAfter(0, RETIRE, { writer, after: next });
    else await ctx.db.patch("admissions", row._id, { collection: "idle" });
    return null;
  },
});

/** docs/spec/sync/retention.yaml, Retired */
export const release = internalMutation({
  get args() {
    return { writer: v.string(), replica: v.string() };
  },
  get returns() {
    return v.null();
  },
  handler: async (ctx, { writer, replica }) => {
    if (await new Retirement(ctx).step(writer, replica))
      await ctx.scheduler.runAfter(0, RELEASE, { writer, replica });
    return null;
  },
});
