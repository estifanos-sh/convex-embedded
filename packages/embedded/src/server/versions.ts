import {
  internalMutationGeneric,
  internalQueryGeneric,
  type RegisteredMutation,
  type RegisteredQuery,
} from "convex/server";
import { v } from "convex/values";

import type { Rendered } from "../../../../docs/spec/fields/log.yaml";

const versionArgs = {
  table: v.string(),
  id: v.string(),
  field: v.string(),
  text: v.string(),
  drop: v.optional(v.string()),
  replace: v.optional(v.string()),
};
const retireArgs = { table: v.string(), versions: v.array(v.string()) };

const hitsArgs = {
  table: v.string(),
  index: v.string(),
  field: v.string(),
  query: v.string(),
  filters: v.array(v.object({ field: v.string(), value: v.any() })),
  cursor: v.union(v.string(), v.null()),
  numItems: v.number(),
};

/** {@link Rendered} */
export class Versions {
  readonly version: RegisteredMutation<"internal", typeof versionArgs, Promise<string | null>>;
  readonly retire: RegisteredMutation<"internal", typeof retireArgs, Promise<null>>;
  readonly hits: RegisteredQuery<"internal", typeof hitsArgs, Promise<unknown>>;

  constructor() {
    this.version = internalMutationGeneric({
      args: versionArgs,
      returns: v.union(v.string(), v.null()),
      handler: async () => null,
    });
    this.retire = internalMutationGeneric({
      args: retireArgs,
      returns: v.null(),
      handler: async () => null,
    });
    this.hits = internalQueryGeneric({
      args: hitsArgs,
      handler: async (ctx) => ({
        snap: ctx.meta.getSnapshotTs(),
        page: [],
        isDone: true,
        continueCursor: "",
      }),
    });
  }
}
