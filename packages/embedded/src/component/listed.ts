import { v } from "convex/values";

import type { Homes, Members } from "../../../../docs/spec/sync/peers.yaml";

/** {@link Members} */
export const listedValidator = () =>
  v.object({
    key: v.string(),
    index: v.int64(),
    relay: v.optional(v.string()),
  });

/** {@link Homes} */
export const homeValidator = () => v.object({ key: v.string(), relay: v.optional(v.string()) });
