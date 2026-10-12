import { type Infer, v } from "convex/values";

/**
 * How a record settled, kept as its receipt: merged as authored, its run's write sequenced under
 * the deployment's writer (`head`), nothing written (`none`), or refused, by its handler or by a
 * Convex limit, with nothing queued.
 */
export const settledValidator = v.union(
  v.literal("merge"),
  v.literal("head"),
  v.literal("none"),
  v.literal("rejected"),
  v.literal("limitExceeded"),
);
export type Settled = Infer<typeof settledValidator>;

/**
 * A push's answer for one record (protocol §3.1): its settlement, or an answer that settles
 * nothing. `reclaimed` is a resend of a held or settled counter with another claim, which the
 * device takes as `EMBEDDED_REPLAY_RECLAIMED`; `acked` a counter its device already acknowledged;
 * `out-of-order` a counter past the next, which writes nothing and names `readyThrough`, from which
 * the device resends; `clock` a record minting below its replica's clock.
 */
export const answerValidator = v.object({
  outcome: v.union(
    settledValidator,
    v.literal("reclaimed"),
    v.literal("acked"),
    v.literal("out-of-order"),
    v.literal("clock"),
  ),
  seq: v.number(),
  readyThrough: v.number(),
  /** The deployment's handle on a settled record (§2.3). */
  handle: v.optional(v.string()),
});
export type Answered = Infer<typeof answerValidator>;

/** `B` as a push reads it, sealed for the push that compiles against it. */
export const baseValidator = v.object({ text: v.string(), token: v.string(), needs: v.number() });
export type Based = Infer<typeof baseValidator>;
