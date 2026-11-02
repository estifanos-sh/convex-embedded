import { type Infer, v } from "convex/values";

import { capabilityValidator } from "./capabilities";
import { headValidator } from "./head";
import type { Follow } from "../../../../../docs/spec/fields/disclosure.yaml";
import type {
  Based,
  Bound,
  Resend,
  Verdict,
} from "../../../../../docs/spec/mutations/admission.yaml";
import type { Expiry } from "../../../../../docs/spec/fields/conflicts.yaml";
import type { Chained } from "../../../../../docs/spec/fields/base.yaml";
import type { Shared } from "../../../../../docs/spec/fields/lineage.yaml";
import type { Twice } from "../../../../../docs/spec/storage/component/heads.md";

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
 * What an applied record's run did besides its collaborative fields, which its receipt keeps so a
 * resend is answered alike: the row each device insert took (by the device's ordinal), each
 * function it scheduled and upload URL it made, and the revision it made for each checkpoint.
 */
export const effectsValidator = v.object({
  inserts: v.array(v.object({ ordinal: v.number(), table: v.string(), id: v.string() })),
  schedules: v.array(v.object({ ordinal: v.number(), id: v.string() })),
  uploads: v.array(v.object({ ordinal: v.number(), url: v.string() })),
  revisions: v.array(v.object({ ordinal: v.number(), revId: v.string() })),
});
export type Effects = Infer<typeof effectsValidator>;

/**
 * Why a refused record's run wrote nothing: it threw, its handler or the deployment refusing to run
 * it (`EMBEDDED_REJECTED`, with the `ConvexError` data thrown, which a Convex client reads as
 * `error.data`), or it crossed a
 * Convex limit (`EMBEDDED_INADMISSIBLE` `limitExceeded`, with Convex's text).
 */
/**
 * The epoch of the deployment's state a device's store replicated, which every push that writes
 * names: `null` before any reset.
 */
export const epochValidator = v.union(v.string(), v.null());

export const errorValidator = v.object({
  code: v.union(v.literal("EMBEDDED_REJECTED"), v.literal("EMBEDDED_INADMISSIBLE")),
  refusal: v.optional(v.literal("limitExceeded")),
  reason: v.optional(v.string()),
  data: v.optional(v.any()),
});
export type Refused = Infer<typeof errorValidator>;

const headedValidator = v.object({ field: v.string(), seq: v.number() });
export type Headed = Infer<typeof headedValidator>;

/**
 * A record's receipt on its writer's admission row, until its device acknowledges it
 * ({@link Resend}).
 */
export const receiptValidator = v.object({
  counter: v.number(),
  claim: v.string(),
  outcome: settledValidator,
  seq: v.number(),
  effects: v.optional(effectsValidator),
  error: v.optional(errorValidator),
  heads: v.optional(v.array(headedValidator)),
  started: v.optional(v.array(v.string())),
});
export type Receipt = Infer<typeof receiptValidator>;

/**
 * A push's answer for one record ({@link Verdict}): its settlement, or an answer
 * that settles nothing. `reclaimed` is a resend of a held or settled counter with another claim,
 * which the device takes as `EMBEDDED_REPLAY_RECLAIMED`; `acked` a counter its device already
 * acknowledged; `out-of-order` a counter past the next, which writes nothing and names
 * `readyThrough`, from which the device resends; `clock` a record minting below its replica's
 * clock, which names the clock the device's next record mints from; `unbound` a record pushed under
 * another identity than its replica's ({@link Bound}), which writes nothing. A merged or Head'ed record's
 * answer follows its fields ({@link Follow}).
 */
export const answerValidator = v.object({
  outcome: v.union(
    settledValidator,
    v.literal("reclaimed"),
    v.literal("acked"),
    v.literal("out-of-order"),
    v.literal("clock"),
    v.literal("unbound"),
  ),
  seq: v.number(),
  readyThrough: v.number(),
  /** The deployment's handle on a settled record. */
  handle: v.optional(v.string()),
  clock: v.optional(v.number()),
  effects: v.optional(effectsValidator),
  error: v.optional(errorValidator),
  /**
   * For a merged or Head'ed record, each field it writes with the capability of the seq the write
   * stands on for the pushing identity: its replica authored the write, so it follows the field
   * until the record resolves, whether or not a page discloses the field.
   */
  follow: v.optional(v.array(v.object({ field: v.string(), seq: v.number(), cap: v.string() }))),
  /**
   * For a Head'ed record, each field its run queued a Head entry in that the record does not
   * write and the push did not start, by `fieldRef`, at the seq the entry stands on
   * ({@link Follow}).
   */
  heads: v.optional(v.array(headedValidator)),
});
export type Answered = Infer<typeof answerValidator>;

/** An `enqueue`'s answer: the record's, and whether it queued a write a batch places. */
export const enqueuedValidator = v.object({ ...answerValidator.fields, queued: v.boolean() });

/** A refused record's answer, and whether its replica's admission row admitted it. */
export const admittedValidator = v.object({ ...answerValidator.fields, admitted: v.boolean() });

/**
 * `B` as a push reads it at seq `base`, sealed for the push that compiles against it: a text's
 * value, or any other kind's whole state (`States`) and the repairs it made of the writer's
 * earlier records; a text's `pin` is its floor ({@link Expiry}); `json` ({@link Shared}).
 */
export const baseValidator = v.object({
  base: v.number(),
  text: v.optional(v.string()),
  /** A rich text's: its marks as `B` renders them, `{ from, to, key, value }` by `from`. */
  marks: v.optional(
    v.array(v.object({ from: v.number(), to: v.number(), key: v.string(), value: v.any() })),
  ),
  /**
   * A text's: `B`'s order (`Branch.frame`), which its compile resolves the run's write on, and how
   * many of the writer's records `B` folds, after which the record stands.
   */
  frame: v.optional(v.bytes()),
  folded: v.optional(v.number()),
  /**
   * A text's: the writer's pin when its device authored the record, the lowest base it stood on:
   * `B` holds only the writer's overrides it had not
   * reached.
   */
  pin: v.optional(v.number()),
  /**
   * Any other kind's: `B`'s pages (`Composite.read`), which its compile opens in the component,
   * and the value it renders, which the run's handler reads.
   */
  state: v.optional(v.bytes()),
  value: v.optional(v.any()),
  json: v.optional(v.string()),
  fixes: v.optional(v.bytes()),
  /**
   * A hosted `B`'s head row as its read found it, which the write that places on it in the same
   * transaction takes instead of reading it again: no write of the field runs between them, since
   * a replicated mutation places its writes once, after its handler.
   */
  head: v.optional(headValidator),
  token: v.string(),
  needs: v.number(),
});
export type Based = Infer<typeof baseValidator>;

/**
 * Rows whose collaborative fields a handler reads, each field with its declared kind, and whether
 * a row may lack it.
 */
const rowValidator = v.object({
  table: v.string(),
  rowId: v.string(),
  fields: v.array(
    v.object({ field: v.string(), kind: v.optional(v.any()), optional: v.optional(v.boolean()) }),
  ),
});
export const rowsValidator = v.array(rowValidator);
export type Rows = Infer<typeof rowsValidator>;

/** {@link Twice} */
export const renderedRowsValidator = v.array(
  v.object({ ...rowValidator.fields, lineage: v.optional(v.string()) }),
);

/** The seq each field a device's run read stands on, by `fieldRef` ({@link Based}). */
export const basesValidator = v.array(
  v.object({
    ref: v.string(),
    base: v.number(),
    cap: v.optional(capabilityValidator),
  }),
);
export type Bases = Infer<typeof basesValidator>;

const splicedValidator = v.union(
  v.object({ path: v.array(v.number()), value: v.string() }),
  v.object({
    path: v.array(v.number()),
    from: v.number(),
    to: v.number(),
    members: v.array(v.string()),
  }),
);

/** {@link Chained} */
const linkedValidator = v.object({
  ...baseValidator.fields,
  chain: v.optional(
    v.object({
      at: v.number(),
      json: v.optional(v.string()),
      edits: v.optional(v.array(splicedValidator)),
    }),
  ),
});
export type Linked = Infer<typeof linkedValidator>;

const rowRead = { table: v.string(), rowId: v.string(), lineage: v.string() };

/** Each row's lineage and its fields' `B`, as a record's handler reads them. */
export const readValidator = v.array(
  v.object({
    ...rowRead,
    fields: v.array(v.object({ field: v.string(), ref: v.string(), base: baseValidator })),
  }),
);
export type Read = Infer<typeof readValidator>;

/** {@link Chained} */
export const linkedReadValidator = v.array(
  v.object({
    ...rowRead,
    fields: v.array(v.object({ field: v.string(), ref: v.string(), base: linkedValidator })),
  }),
);
export type LinkedRead = Infer<typeof linkedReadValidator>;

/**
 * Each field a record's read-ahead read on the push's snapshot (`sequencer.prepare`), with the
 * oldest seq its `B` reads (`needs`), which its settle reads again.
 */
export const stoodValidator = v.array(v.object({ field: v.string(), needs: v.number() }));

/**
 * Each field of `read` with the oldest seq its `B` reads (`Tops.stood`); a field no head holds
 * reads none, its `B` empty and unsealed (`Base.empty`).
 */
export function stood(read: Read | undefined): Infer<typeof stoodValidator> {
  return (read ?? []).flatMap((row) =>
    row.fields.flatMap(({ ref, base }) =>
      base.token === "" ? [] : [{ field: ref, needs: base.needs }],
    ),
  );
}

/**
 * One field's pin as a replica's push carries it: the seq every record its device may still push
 * of the field reads at or above, the lowest floor among them (a record's base, or for a plain
 * text the lowest base among the field's records pending when it was authored, which its `B`
 * folds), or the seq the device holds the field at when none is pending;
 * with the capability a page or feed handed the device for it, which a first pin shows; no seq
 * releases it.
 */
export const pinValidator = v.object({
  field: v.string(),
  seq: v.optional(v.number()),
  capability: v.optional(capabilityValidator),
});
export type Pin = Infer<typeof pinValidator>;

/**
 * The deployment's answer to one pin a push carried, in the order carried: `null` once it took
 * it (raised, released or started), or the typed refusal of a first pin whose capability is not
 * this deployment's for the caller and field, which pins nothing. A refused pin's device holds no
 * pin of the field: it discloses the field again through a page and pins it under the capability
 * that page hands it.
 */
export const pinAnswerValidator = v.union(
  v.null(),
  v.object({
    code: v.literal("EMBEDDED_INVALID_ARGUMENT"),
    refusal: v.union(
      v.literal("capabilityMissing"),
      v.literal("capabilityForeign"),
      v.literal("capabilityStale"),
    ),
  }),
);
export type PinAnswer = Infer<typeof pinAnswerValidator>;
