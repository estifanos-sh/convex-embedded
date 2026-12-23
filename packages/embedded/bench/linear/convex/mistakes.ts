import { v } from "convex/values";

import { replicated } from "./_embedded/mistakes";
import { both, call, given, make, noted } from "./mistaken";

/** The function a nested call's mistakes are of. */
export const taken = replicated.mutation({
  args: { n: v.number(), body: v.optional(v.string()) },
  handler: async () => null,
});

/** docs/spec/runtime/schema.yaml, Checked: literals JSON has no number for, which Convex exports
 * tagged. */
export const literal = replicated.mutation({
  args: { infinity: v.literal(Infinity), nan: v.literal(NaN), zero: v.literal(-0) },
  handler: async () => null,
});

export const made = replicated.mutation({
  args: { at: v.number(), ...given },
  handler: async (ctx, { at, ...given }) => await make(ctx, at, given),
});

/** Row `at` of `run`, its body what mistake `at` was to the handler that caught it. */
export const tried = replicated.mutation({
  args: { run: v.string(), at: v.number() },
  handler: async (ctx, { run, at }) => {
    const mistaken = `${run}/${at}`;
    const id = await ctx.db.insert("reads", { run: mistaken, n: 0, body: "" });
    await ctx.db.insert("reads", { run: mistaken, n: 1, body: "" });
    const gone = await ctx.db.insert("reads", { run: mistaken, n: 2, body: "" });
    await ctx.db.delete(gone);
    const note = String(await call(ctx, "db.insert", "notes", noted));
    const lost = String(await call(ctx, "db.insert", "notes", noted));
    await call(ctx, "db.delete", lost);
    const body = JSON.stringify(
      await both(ctx, at, "mistakes:made", { run: mistaken, id, gone, note, lost }),
    );
    await ctx.db.insert("reads", { run, n: at, body });
    return body;
  },
});
