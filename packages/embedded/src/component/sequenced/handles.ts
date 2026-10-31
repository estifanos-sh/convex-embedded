import { type Infer, v } from "convex/values";

import type { Kept, Typed } from "../../../../../docs/spec/search/handles.yaml";
import type { Table } from "../../../../../docs/spec/search/versions.yaml";

/**
 * Where a searched text's versions go ({@link Table}): the row and field
 * they copy, in the app's `embeddedSearch_<table>`.
 */
export const searchValidator = v.object({
  table: v.string(),
  id: v.string(),
  field: v.string(),
});
export type Searched = Infer<typeof searchValidator>;

export const versionArgs = {
  table: v.string(),
  id: v.string(),
  field: v.string(),
  text: v.string(),
  drop: v.optional(v.string()),
  replace: v.optional(v.string()),
};
export const retireArgs = { table: v.string(), versions: v.array(v.string()) };

/**
 * The handles of the app's internal mutations that write and delete versions (`embedded:version`
 * and `embedded:retire`, `server/versions.ts`), as the app call that reaches the component makes
 * them: a handle names a function of the deployment that made it, so none is kept past the call,
 * or past the jobs it schedules ({@link Kept}), each typed as its mutation ({@link Typed}). Absent
 * where the app's schema searches no collaborative text.
 */
export const handlesValidator = v.object({
  version: v.function({
    fnType: "mutation",
    args: versionArgs,
    returns: v.union(v.string(), v.null()),
  }),
  retire: v.function({ fnType: "mutation", args: retireArgs, returns: v.null() }),
});
export type Handles = Infer<typeof handlesValidator>;
