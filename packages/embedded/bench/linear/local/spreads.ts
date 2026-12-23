import { makeFunctionReference } from "convex/server";
import { v } from "convex/values";

import { local } from "../convex/_embedded/local";

const placed = makeFunctionReference<"mutation">("spreads:place");

/** Places a child under `run`'s first row from a device action, as the notes demo's `image`. */
export const place = local.action({
  args: { run: v.string() },
  handler: async (ctx, { run }): Promise<null> => {
    await ctx.runMutation(placed, { run });
    return null;
  },
});

const seeded = makeFunctionReference<"mutation">("spreads:seed");

/** Seeds `run`'s first row from a device action. */
export const seed = local.action({
  args: { run: v.string() },
  handler: async (ctx, { run }): Promise<null> => {
    await ctx.runMutation(seeded, { run, n: 1 });
    return null;
  },
});

const seeding = makeFunctionReference<"action">("local/spreads:seed");

/** Schedules {@link seed} of `run` a second out, so its host may flush before it is due. */
export const seedLater = local.mutation({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    await ctx.scheduler.runAfter(1_000, seeding, { run });
    return null;
  },
});

const repaid = makeFunctionReference<"mutation">("vaults:repay");

/** Sets `secret`'s pay from a device action, the nested write's pay a sealed argument. */
export const repay = local.action({
  args: { secret: v.string(), vault: v.string(), run: v.string(), salary: v.number() },
  handler: async (ctx, { secret, vault, run, salary }): Promise<null> => {
    await ctx.runMutation(repaid, { secret, vault, run, pay: { owner: "alice", salary } });
    return null;
  },
});

const divulged = makeFunctionReference<"mutation">("vaults:divulged");

/** Runs a mutation from a device action that opens `secret`'s pay and throws an error quoting it. */
export const divulge = local.action({
  args: { secret: v.string() },
  handler: async (ctx, { secret }): Promise<null> => {
    await ctx.runMutation(divulged, { secret });
    return null;
  },
});

const read = makeFunctionReference<"query">("vaults:secret");

/** Reads `secret`'s row by a nested query, its pay opened for the action, and throws an error
 * quoting that pay. */
export const recite = local.action({
  args: { secret: v.string() },
  handler: async (ctx, { secret }): Promise<null> => {
    const row = await ctx.runQuery(read, { secret });
    throw new Error(`quoted ${JSON.stringify(row)}`);
  },
});

const divulging = makeFunctionReference<"action">("local/spreads:divulge");

/** Schedules {@link divulge} of `secret` at once. */
export const divulgeLater = local.mutation({
  args: { secret: v.string() },
  handler: async (ctx, { secret }) => {
    await ctx.scheduler.runAfter(0, divulging, { secret });
    return null;
  },
});

const seated = makeFunctionReference<"mutation">("vaults:seat");

/** Reads `secret`'s row, its pay opened for the action, then runs a mutation past Convex's limit of
 * index ranges. */
export const overspend = local.action({
  args: { secret: v.string(), vault: v.string() },
  handler: async (ctx, { secret, vault }): Promise<null> => {
    await ctx.runQuery(read, { secret });
    await ctx.runMutation(seated, { vault, seats: 0, count: 5_000 });
    return null;
  },
});

const overspending = makeFunctionReference<"action">("local/spreads:overspend");

/** Schedules {@link overspend} of `secret` at once. */
export const overspendLater = local.mutation({
  args: { secret: v.string(), vault: v.string() },
  handler: async (ctx, { secret, vault }) => {
    await ctx.scheduler.runAfter(0, overspending, { secret, vault });
    return null;
  },
});

/** How each scheduled run stands, as JSON. */
export const outcomes = local.query({
  args: {},
  handler: async (ctx) =>
    (await ctx.db.system.query("_scheduled_functions").take(8)).map(({ state }) =>
      JSON.stringify(state),
    ),
});
