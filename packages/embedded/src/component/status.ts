import { type PropertyValidators, v } from "convex/values";

import type { Indexed, Moved, Markers } from "../../../../docs/spec/sync/peers.yaml";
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

/** {@link Ahead}, {@link Wait}, {@link Markers} */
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
