import { v } from "convex/values";

import type { Answered } from "../../../../docs/spec/sync/push.yaml";
import type { References } from "../../../../docs/spec/runtime/modules.yaml";

/** {@link Answered} */
export const changeValidator = () =>
  v.union(
    v.object({ at: v.number(), fields: v.any() }),
    v.object({
      table: v.string(),
      rowId: v.string(),
      fields: v.optional(v.any()),
      refs: v.optional(v.record(v.string(), v.string())),
    }),
  );

/** {@link References} */
export const paginationOptsValidator = () =>
  v.object({
    numItems: v.number(),
    cursor: v.union(v.string(), v.null()),
    endCursor: v.optional(v.union(v.string(), v.null())),
    id: v.optional(v.number()),
    maximumRowsRead: v.optional(v.number()),
    maximumBytesRead: v.optional(v.number()),
  });
