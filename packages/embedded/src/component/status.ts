import { v } from "convex/values";

import type { Indexed, Moved } from "../../../../docs/spec/sync/peers.yaml";

export const statusValidator = () =>
  v.object({ counter: v.number(), through: v.optional(v.number()) });

/** {@link Moved} */
export const nextValidator = () =>
  v.object({
    writer: v.string(),
    from: v.number(),
    status: v.union(v.null(), statusValidator()),
    ready: v.optional(v.number()),
    index: v.optional(v.number()),
  });

/** {@link Indexed}, {@link Moved} */
export const statusAnswerValidator = () =>
  v.object({
    status: v.union(v.null(), statusValidator()),
    index: v.optional(v.number()),
    next: v.optional(nextValidator()),
  });
