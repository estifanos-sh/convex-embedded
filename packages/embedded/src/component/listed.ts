import { v } from "convex/values";

import type { Homes, Members } from "../../../../docs/spec/sync/peers.yaml";

/** A row as its principal's devices read it ({@link Members}). */
export const listedValidator = () =>
  v.object({
    key: v.string(),
    index: v.int64(),
    relay: v.optional(v.string()),
  });

/** A co-member's device as a room's member reads it ({@link Homes}): its key and home relay. */
export const homeValidator = () => v.object({ key: v.string(), relay: v.optional(v.string()) });
