import { v } from "convex/values";

import type { Members } from "../../../../docs/spec/sync/peers.yaml";

/** A row as its principal's devices read it ({@link Members}). */
export const listedValidator = () =>
  v.object({
    key: v.string(),
    index: v.int64(),
    relay: v.optional(v.string()),
  });
