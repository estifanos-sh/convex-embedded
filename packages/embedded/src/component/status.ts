import { type Infer, v } from "convex/values";

import type { Settled, Slice } from "../../../../docs/spec/fields/log.yaml";
import type { Indexed, Moved } from "../../../../docs/spec/sync/peers.yaml";
import type { Ahead, Wait } from "../../../../docs/spec/sync/reclaim.yaml";

/** {@link Slice}, {@link Settled} */
export const narrowedValidator = () =>
  v.union(
    v.object({ kind: v.literal("rows"), limit: v.number() }),
    v.object({ kind: v.literal("flip") }),
  );
export type Narrowed = Infer<ReturnType<typeof narrowedValidator>>;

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
