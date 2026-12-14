import { v } from "convex/values";

import { e } from "@estifanos-sh/convex-embedded/values";

import { replicated } from "./_embedded/secrets";

/**
 * `secret`'s pay set to `pay`, a sealed argument whose validator sits at no table field and admits
 * any salary: a default export, whose path `secrets` spells this module and no table, so the
 * argument is bound to `secrets:default` and sealed again to `secrets.pay`, checked against that
 * field's validator (docs/spec/fields/sealed.yaml, Call, Bound).
 */
export default replicated.mutation({
  args: {
    secret: v.id("secrets"),
    vault: v.id("vaults"),
    pay: e.sealed(v.object({ owner: v.string(), salary: v.any() }), "vault"),
  },
  handler: async (ctx, { secret, pay }) => {
    await ctx.db.patch("secrets", secret, { pay });
    return null;
  },
});
