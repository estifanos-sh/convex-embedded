import { getAuthUserId } from "@convex-dev/auth/server";
import { ConvexError, v } from "convex/values";

import { type QueryCtx, replicated, revisions } from "./_embedded/vaults";
import { pay as sealedPay } from "./schema";

/** Removes `user` from `vault`, which only a member may. */
export const remove = replicated.mutation({
  args: { vault: v.id("vaults"), user: v.string() },
  handler: async (ctx, { vault, user }) => {
    const caller = await getAuthUserId(ctx);
    const rows = await ctx.db
      .query("vaultMembers")
      .withIndex("by_vault_and_user", (q) => q.eq("vault", vault))
      .collect();
    if (!rows.some((row) => row.user === caller)) throw new ConvexError({ code: "NOT_A_MEMBER" });
    for (const row of rows) if (row.user === user) await ctx.db.delete(row._id);
  },
});

/**
 * A sealed vault of `run` whose one member is its caller, and its secret paid `pay`: the `parked`
 * row's audience, created with its first sealed value as the notes demo's `spaces:create` creates a
 * space with its name (docs/spec/fields/sealed.yaml, Unkeyed).
 */
export const create = replicated.mutation({
  args: { run: v.string(), pay: sealedPay },
  handler: async (ctx, { run, pay }) => {
    const caller = await getAuthUserId(ctx);
    if (caller === null) throw new ConvexError({ code: "SIGNED_OUT" });
    const vault = await ctx.db.insert("vaults", { run, kind: "sealed" });
    await ctx.db.insert("vaultMembers", { vault, user: caller });
    const secret = await ctx.db.insert("secrets", { vault, n: 0, pay });
    return { vault, secret };
  },
});

/** Whether the deployment flagged `run`: the flag is the deployment's alone (`notes:flag`). */
async function flagged(ctx: QueryCtx, run: string): Promise<boolean> {
  const flag = await ctx.db
    .query("flags")
    .withIndex("by_run", (q) => q.eq("run", run))
    .first();
  return flag !== null;
}

/**
 * `secret`'s pay set to `pay`, a sealed argument: the `parked` row's nested write, refused once
 * the deployment flagged `run`.
 */
export const repay = replicated.mutation({
  args: {
    secret: v.id("secrets"),
    vault: v.id("vaults"),
    run: v.string(),
    pay: sealedPay,
  },
  handler: async (ctx, { secret, run, pay }) => {
    if (await flagged(ctx, run)) throw new ConvexError({ code: "REFUSED", run });
    await ctx.db.patch("secrets", secret, { pay });
    return null;
  },
});

/** `secret`'s revisions, newest first. */
export const history = replicated.query({
  args: { secret: v.id("secrets") },
  handler: async (ctx, { secret }) =>
    await revisions("secrets").list(ctx, secret, { numItems: 10, cursor: null }),
});
