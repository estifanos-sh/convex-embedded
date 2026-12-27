import { type Infer, v } from "convex/values";

import { nextValidator } from "../component/status";
import { versionValidator } from "../component/chunked/version";
import { barredValidator } from "../lib/envelopes";
import { Crossed } from "./crossed";

/** A held field's chunks as `embedded:pull` answers them once its control started, and as a push
 * answers them with each held member's index ({@link Indexed}). */
export const startedValidator = () =>
  v.object({
    kind: v.literal("started"),
    control: versionValidator(),
    seed: v.string(),
    seeded: v.optional(versionValidator()),
    /** docs/spec/fields/log.yaml, Reseeded */
    floor: v.optional(v.number()),
    row: v.object({ version: v.optional(versionValidator()), digest: v.string() }),
    router: v.bytes(),
    directory: v.optional(v.bytes()),
    nested: v.array(
      v.object({
        address: v.array(v.string()),
        router: v.bytes(),
        directory: v.optional(v.bytes()),
        /** docs/spec/fields/kinds.yaml, Composed */
        docs: v.optional(v.array(v.object({ inc: v.number(), chunk: v.bytes() }))),
        maps: v.optional(v.array(v.bytes())),
      }),
    ),
    chunks: v.array(v.object({ inc: v.number(), chunk: v.bytes() })),
    maps: v.array(v.bytes()),
    /** docs/spec/fields/merge.yaml, Floor */
    retired: v.optional(v.number()),
    own: v.optional(v.number()),
    /** docs/spec/sync/reclaim.yaml, Ahead */
    folded: v.optional(v.number()),
    members: v.optional(
      v.array(
        v.object({
          writer: v.string(),
          ready: v.optional(v.number()),
          index: v.optional(v.number()),
          next: v.optional(nextValidator()),
          sealed: v.optional(v.literal(true)),
          /** docs/spec/sync/peers.yaml, Placed */
          folded: v.optional(v.number()),
        }),
      ),
    ),
    raw: v.optional(v.any()),
  });

export const forwardedValidator = () => v.object({ value: v.any() });

/** docs/spec/mutations/online.yaml, Barrier */
export type Barred = Infer<ReturnType<typeof barredValidator>>;

/** docs/spec/storage/outbox.md, Twice; docs/spec/mutations/online.yaml, Barrier */
export const refusedValidator = () =>
  v.object({
    refused: v.object({
      message: v.string(),
      data: v.optional(v.any()),
      barred: v.optional(barredValidator()),
    }),
  });

/** docs/spec/storage/outbox.md, Twice */
export const outcomeValidator = () => v.union(forwardedValidator(), refusedValidator());
export type ForwardOutcome = Infer<ReturnType<typeof outcomeValidator>>;

/** docs/spec/storage/outbox.md, Twice, Late */
export const keptValidator = () =>
  v.union(
    outcomeValidator(),
    v.object({ reclaimed: v.literal(true) }),
    /** docs/spec/sync/reset.md, Pushed */
    v.object({ moved: v.literal(true) }),
  );
export type Kept = Infer<ReturnType<typeof keptValidator>>;
export const keptCrossing = new Crossed(keptValidator);

/** docs/spec/storage/outbox.md, Twice */
export interface ForwardAsk {
  readonly replicaId: string;
  readonly mutationId: string;
  readonly next?: number;
  /** docs/spec/sync/reset.md, Pushed; docs/spec/mutations/online.yaml, Barrier */
  readonly epoch?: string | null;
  readonly outcome: ForwardOutcome;
}
