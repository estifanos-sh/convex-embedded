import { v } from "convex/values";

import { Pass } from "./pass";
import { Audit } from "./sequenced/audit";
import { Stamp } from "./stamp";
import { internalMutation } from "./server";
import type { Audited } from "../../../../docs/spec/sync/drift.yaml";

/** {@link Audited}: one field, run with `npx convex run --component embedded audit:field`. */
export const field = internalMutation({
  args: { field: v.string(), repair: v.optional(v.boolean()) },
  returns: v.union(
    v.null(),
    v.object({
      seq: v.number(),
      match: v.boolean(),
      at: v.union(v.number(), v.null()),
      rendered: v.number(),
      version: v.number(),
    }),
  ),
  handler: async (ctx, { field, repair }) => {
    await Stamp.admit(ctx);
    return await new Audit(ctx).field(field, repair === true);
  },
});

/** {@link Audited}: every field, run with `npx convex run --component embedded audit:begin`. */
export const begin = internalMutation({
  args: { repair: v.optional(v.boolean()) },
  returns: v.null(),
  handler: async (ctx, { repair }) => {
    await Stamp.admit(ctx);
    await new Pass(ctx).start({ pass: "audit", repair: repair === true });
    return null;
  },
});

export const experimental_reuseContext = true;
