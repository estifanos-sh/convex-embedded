import { v } from "convex/values";

import type { Answered } from "../../../../docs/spec/sync/push.yaml";

/**
 * {@link Answered}: one row a record's run wrote, as its answer names it: the record's row `at` as
 * its device sent its digest, left as the device holds it, with the creation time the deployment
 * gave an insert and the values it holds of its collaborative fields; or the row whole, `fields`
 * absent for a deletion.
 */
export const changeValidator = () =>
  v.union(
    v.object({ at: v.number(), creationTime: v.optional(v.number()), fields: v.optional(v.any()) }),
    v.object({ table: v.string(), rowId: v.string(), fields: v.optional(v.any()) }),
  );

/**
 * `convex/server`'s `paginationOptsValidator`, restated so a replica running the component in the
 * browser never loads `convex/server`; it exports the same validator JSON, so the API is unchanged.
 */
export const paginationOptsValidator = () =>
  v.object({
    numItems: v.number(),
    cursor: v.union(v.string(), v.null()),
    endCursor: v.optional(v.union(v.string(), v.null())),
    id: v.optional(v.number()),
    maximumRowsRead: v.optional(v.number()),
    maximumBytesRead: v.optional(v.number()),
  });
