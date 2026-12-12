import { type Infer, v } from "convex/values";

import { namedValidator } from "./lineage";
import { pagedValidator } from "../../server/paged";
import type {
  Bound,
  Reminted,
  Resend,
  Verdict,
} from "../../../../../docs/spec/mutations/admission.yaml";
import type { Held } from "../../../../../docs/spec/mutations/replay.yaml";
import type {
  Answered as AnsweredLaw,
  Feed,
  Reread,
} from "../../../../../docs/spec/fields/log.yaml";
import type { Tail } from "../../../../../docs/spec/fields/feeds.yaml";
import type { Diverged } from "../../../../../docs/spec/sync/drift.yaml";
import type { Answered as AnsweredPush } from "../../../../../docs/spec/sync/push.yaml";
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

/** {@link AnsweredLaw} */
export const committedValidator = () => v.object({ field: v.string() });
export type Committed = Infer<ReturnType<typeof committedValidator>>;

/** {@link Resend} */
/** How a record's write of a field held as chunks stood: applied, replaced by the deployment's
 * correction, or refused with its code. A record's verdicts stand in its held fields' order,
 * which names each one's field (docs/spec/fields/merge.yaml, Verdicts). */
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

export const receiptValidator = () =>
  v.object({
    counter: v.number(),
    claim: v.string(),
    seed: v.bytes(),
    outcome: settledValidator(),
    effects: v.optional(effectsValidator()),
    error: v.optional(errorValidator()),
    fields: v.optional(v.array(committedValidator())),
    /** {@link Resend} */
    held: v.optional(judgedValidator()),
    /** {@link Resent} */
    bare: v.optional(pagedValidator(bareValidator())),
    /** {@link Reminted} */
    keyed: v.optional(keyedValidator()),
  });
export type Receipt = Infer<ReturnType<typeof receiptValidator>>;

/** {@link Verdict}, {@link Bound} */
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
      v.literal("held"),
    ),
    readyThrough: v.number(),
    clock: v.optional(v.number()),
    stamp: v.optional(v.number()),
    effects: v.optional(answeredEffectsValidator()),
    error: v.optional(errorValidator()),
    fields: v.optional(v.array(committedValidator())),
    held: v.optional(judgedValidator()),
    /** A `held` record's row, the key `(ts, seq)` of its log's last row on the call's snapshot,
     * which the row's settle passes before the record goes again, and the backlog of every row it
     * holds, in rows past each control's `through` (docs/spec/fields/log.yaml, Hold, Owed). */
    wait: v.optional(
      v.object({
        table: v.string(),
        rowId: v.string(),
        ts: v.int64(),
        seq: v.number(),
        backlog: v.number(),
      }),
    ),
    /** {@link Resent} */
    bare: v.optional(pagedValidator(bareValidator())),
  });
export type Answered = Infer<ReturnType<typeof answerValidator>>;

/** {@link Held} */
export const admissionValidator = () => v.union(v.null(), admissionRowValidator());

/** {@link Held} */
export const admissionRowValidator = () =>
  v.object({
    _id: v.id("admissions"),
    writer: v.string(),
    identity: v.optional(v.string()),
    root: v.optional(v.string()),
    readyThrough: v.number(),
    clock: v.number(),
    acked: v.optional(v.number()),
    sealed: v.optional(v.literal(true)),
  });
export type Admission = Infer<ReturnType<typeof admissionValidator>>;

export const admittedValidator = () =>
  v.object({
    ...answerValidator().fields,
    admitted: v.boolean(),
    admission: admissionValidator(),
  });

export const cursorValidator = () => v.object({ ts: v.int64(), seq: v.number() });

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
