import { Migrations } from "@convex-dev/migrations";
import { v } from "convex/values";

import { components, internal } from "./_generated/api.d";
import { remote } from "./embedded";
import schema from "./schema";

const { internalMutation } = remote;
const migrations = new Migrations(components.migrations, { internalMutation, schema });

export const normalizeUpdatedAt = migrations.define({
  table: "documents",
  customRange: (query) => query.withIndex("by_updatedAt", (q) => q.lt("updatedAt", 0)),
  // `title` is a CRDT field: a raw patch here would rewrite the materialized column without a
  // causal effect behind it, so this migration only normalizes plain columns.
  migrateOne: (_ctx, document) => ({ updatedAt: Math.abs(document.updatedAt) }),
});

export const run = remote.mutation({
  args: {},
  returns: v.null(),
  handler: async (ctx): Promise<null> => {
    await ctx.runMutation(internal.migrations.normalizeUpdatedAt, {
      cursor: null,
      reset: true,
      oneBatchOnly: true,
    });
    return null;
  },
});
