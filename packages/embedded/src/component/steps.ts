import { v } from "convex/values";

import { Reference } from "../lib/reference";
import { Free } from "./chunked/free";
import type { internal } from "./_generated/api";
import { Pass } from "./pass";
import { Reaper } from "./reaper";
import { Reset } from "./reset";
import { releaseValidator, Retirement } from "./retirement";
import { Collect } from "./sequenced/collect";
import { collectionValidator, Receipts } from "./sequenced/receipts";
import { step } from "./server";
import type { Retired, Slot } from "../../../../docs/spec/mutations/admission.yaml";
import type { Gone } from "../../../../docs/spec/sync/keys.yaml";
import type { Folded } from "../../../../docs/spec/sync/reset.md";

export const experimental_reuseContext = true;

/** docs/spec/sync/retention.yaml, Retired */
const RELEASE = Reference.encode<typeof internal.steps.release>("steps:release");

/** {@link Retired} */
const RETIRE = Reference.encode<typeof internal.steps.retire>("steps:retire");

/** {@link Folded}, {@link Gone}; docs/spec/sync/retention.yaml, Logged */
export const pass = step({
  get args() {
    return { marker: v.id("passes") };
  },
  handler: async (ctx, { marker }) => {
    const reset = await Reset.waiting(ctx.db);
    // docs/spec/sync/reset.md, Passes
    if (!reset.folds) return;
    await new Pass(ctx).run(marker, async (taken) => {
      if (taken.pass === "free") return await new Free(ctx).step(taken);
      const work = await new Reaper(ctx).pass(taken);
      if ((work.gone ?? 0) < work.rows.length) return work;
      const left = await new Collect(ctx).step(work);
      const field = reset.waits?.field;
      if (work.rows.some(({ fields }) => field !== undefined && fields.includes(field)))
        await Reset.wake(ctx, reset.waits);
      return left;
    });
  },
});

/** docs/spec/sync/reset.md, Slices */
export const reset = step({
  get args() {
    return { stamp: v.id("contracts"), slice: v.number() };
  },
  handler: async (ctx, { stamp, slice }) => {
    await new Reset(ctx).step(stamp, slice);
  },
});

/** {@link Retired}, {@link Slot} */
export const retire = step({
  get args() {
    return { writer: v.string(), at: collectionValidator };
  },
  handler: async (ctx, { writer, at }) => {
    const { receipts, row } = await Receipts.open(ctx.db, writer);
    if (row === null) return;
    const next = await Receipts.collect(
      ctx,
      writer,
      at,
      row.acked ?? -1,
      row.retiredForwards,
      row.retiredAmends,
      row.retiredThrough,
    );
    const retiredForwards = Receipts.progressed(at, next, row);
    const retiredThrough = Receipts.retired(next, row);
    const retiredAmends = Receipts.amended(at, next, row);
    if (next !== undefined) await ctx.scheduler.runAfter(0, RETIRE, { writer, at: next });
    await receipts.kept(row, {
      ...(next === undefined ? { collection: "idle" as const } : {}),
      ...(retiredForwards === undefined ? {} : { retiredForwards }),
      ...(retiredAmends === undefined ? {} : { retiredAmends }),
      ...(retiredThrough === undefined ? {} : { retiredThrough }),
    });
  },
});

/** docs/spec/sync/retention.yaml, Retired */
export const release = step({
  get args() {
    return { writer: v.string(), replica: v.string(), at: releaseValidator };
  },
  handler: async (ctx, { writer, replica, at }) => {
    const next = await new Retirement(ctx).step(writer, replica, at);
    if (next !== undefined) await ctx.scheduler.runAfter(0, RELEASE, { writer, replica, at: next });
  },
});
