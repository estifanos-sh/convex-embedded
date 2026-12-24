import { v } from "convex/values";

import type { Indexed, Moved } from "../../../../docs/spec/sync/peers.yaml";
import type { Ahead, Wait } from "../../../../docs/spec/sync/reclaim.yaml";

/** {@link Moved} */
export const nextValidator = () =>
  v.object({
    writer: v.string(),
    from: v.number(),
    ready: v.optional(v.number()),
    index: v.optional(v.number()),
  });

/** {@link Indexed}, {@link Moved} */
export const statusAnswerValidator = () =>
  v.object({
    index: v.optional(v.number()),
    next: v.optional(nextValidator()),
  });

/** {@link Ahead}, {@link Wait} */
export const memberValidator = () =>
  v.object({
    ready: v.optional(v.number()),
    clock: v.optional(v.number()),
    sealed: v.optional(v.literal(true)),
  });
