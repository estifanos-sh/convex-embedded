import { v } from "convex/values";

import type { References } from "../../../../docs/spec/runtime/modules.yaml";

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
