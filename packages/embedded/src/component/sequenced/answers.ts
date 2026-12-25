import { type Infer, v } from "convex/values";

import { namedValidator } from "./lineage";
import { rowValidator } from "../../schema/embedded";
import { pagedValidator } from "../../server/paged";
import type {
  Bound,
  Reminted,
  Resend,
  Verdict,
} from "../../../../../docs/spec/mutations/admission.yaml";
import type { Held } from "../../../../../docs/spec/mutations/replay.yaml";
import type { Prepared, Feed, Reread } from "../../../../../docs/spec/fields/log.yaml";
import type { Birth, Tail } from "../../../../../docs/spec/fields/feeds.yaml";
import type { Diverged } from "../../../../../docs/spec/sync/drift.yaml";
import type { Answered as AnsweredPush, Lost } from "../../../../../docs/spec/sync/push.yaml";
import type { Resent } from "../../../../../docs/spec/sync/reclaim.yaml";
import type { Epoch } from "../../../../../docs/spec/sync/reset.md";

export const settledValidator = () =>
  v.union(
    v.literal("merge"),
    v.literal("head"),
    v.literal("none"),
    v.literal("rejected"),
    v.literal("limitExceeded"),
  );
export type Settled = Infer<ReturnType<typeof settledValidator>>;

/** {@link Resend} */
export const effectsValidator = () =>
  v.object({
    inserts: v.string(),
    schedules: v.array(v.object({ ordinal: v.number(), id: v.string() })),
    uploads: v.array(v.object({ ordinal: v.number(), url: v.string() })),
    revisions: v.array(v.object({ ordinal: v.number(), revId: v.string() })),
  });
export type Effects = Infer<ReturnType<typeof effectsValidator>>;

/** {@link AnsweredPush} */
export const answeredEffectsValidator = () =>
  v.object({
    inserts: v.optional(effectsValidator().fields.inserts),
    schedules: v.optional(effectsValidator().fields.schedules),
    uploads: v.optional(effectsValidator().fields.uploads),
    revisions: v.optional(effectsValidator().fields.revisions),
  });
export type AnsweredEffects = Infer<ReturnType<typeof answeredEffectsValidator>>;

/** {@link Epoch} */
export const epochValidator = () => v.union(v.string(), v.null());

export const errorValidator = () =>
  v.object({
    code: v.union(v.literal("EMBEDDED_REJECTED"), v.literal("EMBEDDED_INADMISSIBLE")),
    refusal: v.optional(v.literal("limitExceeded")),
    reason: v.optional(v.string()),
    data: v.optional(v.any()),
  });
export type Refused = Infer<ReturnType<typeof errorValidator>>;

/** {@link Prepared} */
export const committedValidator = () => v.object({ field: v.string() });
export type Committed = Infer<ReturnType<typeof committedValidator>>;

/** {@link Resend}; docs/spec/fields/merge.yaml, Verdicts */
export const heldAnswerValidator = () =>
  v.object({
    verdict: v.union(
      v.literal("applied"),
      v.literal("reminted"),
      v.literal("replaced"),
      v.literal("refused"),
    ),
    correction: v.optional(v.bytes()),
    code: v.optional(v.string()),
    /** {@link Reminted} */
    rows: v.optional(pagedValidator(v.object({ address: v.array(v.string()), row: v.bytes() }))),
  });
export type HeldAnswer = Infer<ReturnType<typeof heldAnswerValidator>>;

/** {@link Resend} */
export const judgedValidator = () =>
  v.object({
    each: v.string(),
    code: v.optional(v.string()),
    corrections: v.optional(pagedValidator(v.object({ at: v.number(), correction: v.bytes() }))),
    /** {@link Reminted} */
    keyed: v.optional(keyedValidator()),
  });

/** {@link Reminted} */
export const keyedValidator = () =>
  pagedValidator(
    v.object({
      at: v.number(),
      field: v.string(),
      address: v.array(v.string()),
      row: v.bytes(),
      more: v.optional(v.literal(true)),
    }),
  );
export type Keyed = Infer<ReturnType<typeof keyedValidator>>;
export type HeldVerdicts = Infer<ReturnType<typeof judgedValidator>>;

/** {@link Resent} */
export const bareValidator = () =>
  v.object({ field: v.string(), digest: v.string(), own: v.optional(v.number()) });
export type Bare = Infer<ReturnType<typeof bareValidator>>;

/** {@link Birth}: a row a record inserted and the digest of each collaborative field as the
 * insert's transaction left it. */
export const birthValidator = () =>
  v.object({
    ...rowValidator().fields,
    digests: v.array(v.object({ name: v.string(), digest: v.string() })),
  });

/** {@link Resend}: what an answer repeats of its record's receipt as the receipt keeps it. */
const keptFields = () => ({
  error: v.optional(errorValidator()),
  fields: v.optional(v.array(committedValidator())),
  /** {@link Resend} */
  held: v.optional(judgedValidator()),
  /** {@link Resent} */
  bare: v.optional(pagedValidator(bareValidator())),
  /** {@link Birth} */
  births: v.optional(pagedValidator(birthValidator())),
});

/** {@link Resend}, {@link Lost} */
export const receiptValidator = () =>
  v.object({
    counter: v.number(),
    at: v.commitTs(),
    seed: v.bytes(),
    outcome: settledValidator(),
    effects: v.optional(effectsValidator()),
    ...keptFields(),
    /** {@link Reminted} */
    keyed: v.optional(keyedValidator()),
  });
export type Receipt = Infer<ReturnType<typeof receiptValidator>>;

/** docs/spec/sync/keys.yaml, Resealed */
export const resealValidator = () =>
  v.object({ handle: v.bytes(), generation: v.number(), row: v.string() });

/** {@link Verdict}, {@link Bound}, {@link Lost} */
export const answerValidator = () =>
  v.object({
    outcome: v.union(
      settledValidator(),
      v.literal("reclaimed"),
      v.literal("acked"),
      v.literal("out-of-order"),
      v.literal("clock"),
      v.literal("unbound"),
      v.literal("taken"),
      v.literal("stale"),
      v.literal("reseal"),
      v.literal("filed"),
    ),
    readyThrough: v.number(),
    /** docs/spec/sync/keys.yaml, Resealed */
    reseal: v.optional(v.array(resealValidator())),
    at: v.optional(v.int64()),
    clock: v.optional(v.number()),
    stamp: v.optional(v.number()),
    effects: v.optional(answeredEffectsValidator()),
    ...keptFields(),
  });
export type Answered = Infer<ReturnType<typeof answerValidator>>;

/** docs/spec/mutations/admission.yaml, Session */
export const callerValidator = () =>
  v.union(
    v.object({
      kind: v.literal("read"),
      identity: v.optional(v.string()),
      session: v.optional(v.string()),
    }),
    v.object({ kind: v.literal("unread"), session: v.string() }),
  );
export type Caller = Infer<ReturnType<typeof callerValidator>>;

/** {@link Held} */
export const admissionValidator = () => v.union(v.null(), admissionRowValidator());

/** {@link Held} */
export const admittedValidator = () =>
  v.object({
    writer: v.string(),
    /** docs/spec/sync/auth/partitions.yaml, Partition */
    identity: v.optional(v.string()),
    /** docs/spec/fields/ids.yaml, Root */
    root: v.optional(v.string()),
    /** docs/spec/mutations/admission.yaml, Counter */
    readyThrough: v.optional(v.number()),
    /** docs/spec/fields/ids.yaml, Counter */
    clock: v.number(),
    /** docs/spec/mutations/admission.yaml, Retired */
    acked: v.optional(v.number()),
    /** docs/spec/mutations/admission.yaml, Retired */
    retiredThrough: v.optional(v.number()),
    /** docs/spec/storage/outbox.md, Twice */
    retiredForwards: v.optional(retiredForwardsValidator()),
    /** docs/spec/sync/reclaim.yaml, Sealed; docs/spec/sync/retention.yaml, Retired */
    ended: v.optional(v.union(v.literal("sealed"), v.literal("retired"))),
    /** docs/spec/mutations/admission.yaml, Amended */
    retiredAmends: v.optional(retiredAmendsValidator()),
    /** docs/spec/mutations/admission.yaml, Retired */
    retireAt: v.optional(retireAtValidator()),
    /** docs/spec/mutations/admission.yaml, Session */
    session: v.optional(v.string()),
  });

/** docs/spec/storage/outbox.md, Twice */
export const retiredForwardValidator = () => v.object({ ready: v.number(), at: v.number() });

/** docs/spec/storage/outbox.md, Twice */
export const retiredForwardsValidator = () =>
  v.union(
    v.object({ kind: v.literal("past"), past: retiredForwardValidator() }),
    v.object({ kind: v.literal("above"), ready: v.number() }),
  );
export type RetiredForwards = Infer<ReturnType<typeof retiredForwardsValidator>>;

/** docs/spec/mutations/admission.yaml, Amended */
export const retiredAmendsValidator = () =>
  v.union(
    v.object({ kind: v.literal("past"), counter: v.number(), at: v.number() }),
    v.object({ kind: v.literal("above"), counter: v.number() }),
  );
export type RetiredAmends = Infer<ReturnType<typeof retiredAmendsValidator>>;

/** docs/spec/mutations/admission.yaml, Retired */
export const retireAtValidator = () =>
  v.union(
    v.object({ kind: v.literal("none") }),
    v.object({ kind: v.literal("at"), counter: v.number() }),
  );
export type RetireAt = Infer<ReturnType<typeof retireAtValidator>>;

/** {@link Held} */
export const admissionRowValidator = () => admittedValidator().extend({ _id: v.id("admissions") });
export type Admission = Infer<ReturnType<typeof admissionValidator>>;

export const cursorValidator = () => v.object({ ts: v.int64(), seq: v.number() });

/** {@link Tail} */
export const followFields = () => ({
  field: v.string(),
  cap: v.optional(v.string()),
  upTo: v.optional(v.int64()),
  cursor: v.union(cursorValidator(), v.null()),
  own: v.optional(v.string()),
  bound: v.optional(v.int64()),
});

/** {@link Feed}, {@link Diverged}, {@link Reread} */
export const feedValidator = () =>
  v.object({
    rows: v.array(v.object({ row: v.bytes(), refused: v.optional(v.literal(true)) })),
    prefix: v.number(),
    cursor: v.union(cursorValidator(), v.null()),
    more: v.boolean(),
    named: v.array(namedValidator()),
    diverged: v.optional(v.literal(true)),
    shown: v.optional(v.number()),
  });

/** {@link Tail} */
export const tailedValidator = () =>
  v.object({
    field: v.string(),
    ...feedValidator().fields,
    upTo: v.int64(),
  });

/** docs/spec/fields/feeds.yaml, CapabilityRefused */
export const refusedTailValidator = () =>
  v.object({
    field: v.string(),
    refusal: v.union(v.literal("capabilityMissing"), v.literal("capabilityForeign")),
  });

/** docs/spec/fields/feeds.yaml, Tail */
export const tailsValidator = () => v.array(v.union(tailedValidator(), refusedTailValidator()));
