import { v } from "convex/values";

import type { Indexed, Moved } from "../../../../docs/spec/sync/peers.yaml";

export const statusValidator = () =>
  v.object({ counter: v.number(), through: v.optional(v.number()) });

/** {@link Moved}: the writer that succeeded a member's, the push of it its push 0 took over, and
 * what its own status read answers. */
export const nextValidator = () =>
  v.object({
    writer: v.string(),
    from: v.number(),
    status: v.union(v.null(), statusValidator()),
    ready: v.optional(v.number()),
    index: v.optional(v.number()),
  });

/** A status read's answer, as the component's `status` gives it and `embedded:pull` hands it on:
 * the writer's status of the field and, for a member's placed record, its index
 * ({@link Indexed}) and its successor ({@link Moved}). */
export const statusAnswerValidator = () =>
  v.object({
    status: v.union(v.null(), statusValidator()),
    index: v.optional(v.number()),
    next: v.optional(nextValidator()),
  });
