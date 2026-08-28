import { Migrations } from "@convex-dev/migrations";

import { components, internal } from "./_generated/api.d";
import { internalMutation } from "./_generated/server.d";
import schema from "./schema";

const migrations = new Migrations(components.migrations, {
  internalMutation,
  schema,
});

export const normalizeUpdatedAt = migrations.define({
  table: "documents",
  customRange: (query) => query.withIndex("by_updatedAt", (q) => q.lt("updatedAt", 0)),
  // `title` is a CRDT field: a raw patch here would rewrite the materialized column without a
  // causal effect behind it, so this migration only normalizes plain columns.
  migrateOne: (_ctx, document) => ({ updatedAt: Math.abs(document.updatedAt) }),
});

export const run = migrations.runner(internal.migrations.normalizeUpdatedAt);
