import { type PropertyValidators, v } from "convex/values";

import type { Indexed, Moved, Released } from "../../../../docs/spec/sync/peers.yaml";
import type { Ahead, Wait } from "../../../../docs/spec/sync/reclaim.yaml";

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

/** {@link Ahead}, {@link Wait}, {@link Released} */
export const markersValidator = <Id extends PropertyValidators>(id: Id) =>
  v.object({
    markers: v.array(
      v.object({
        ...id,
        field: v.string(),
        flipped: v.array(v.object({ counter: v.number(), code: v.string() })),
      }),
    ),
    ready: v.optional(v.number()),
    clock: v.optional(v.number()),
    sealed: v.optional(v.literal(true)),
  });
