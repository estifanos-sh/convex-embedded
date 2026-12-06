import { type Infer, v } from "convex/values";

import { effectsValidator, epochValidator, settledValidator } from "./sequenced/answers";
import { envelopeValidator } from "./sequenced/claim";
import { cutValidator } from "./sequenced/cut";
import { positionsValidator } from "./sequenced/lineage";
import { tailValidator } from "./sequenced/tail";
import { pagedValidator } from "../server/paged";
import { roomPushValidator } from "./room";
import type { Deferred } from "../../../../docs/spec/fields/log.yaml";

export const rowValidator = () => v.object({ table: v.string(), rowId: v.string() });

export const ownerValidator = () =>
  v.object({ table: v.string(), rowId: v.string(), name: v.string() });

export const stepValidator = () => v.object({ digest: v.string(), row: v.optional(v.bytes()) });

/** {@link Deferred}: what a record did beyond its collaborative fields that its effects
 * do not carry: the rows whose plain fields it changed, the rows it deleted, the files it stored,
 * and the scheduled functions it cancelled and files it deleted. */
export const beyondValidator = () =>
  v.object({ plain: v.number(), deleted: v.number(), files: v.number(), removed: v.number() });
export type Beyond = Infer<ReturnType<typeof beyondValidator>>;

const writeValidator = () =>
  v.object({
    field: v.string(),
    owner: ownerValidator(),
    kind: v.any(),
    started: v.boolean(),
    wake: v.optional(v.string()),
    at: v.optional(v.number()),
    compile: v.optional(
      v.object({
        head: v.optional(v.any()),
        digest: v.optional(v.string()),
        written: v.optional(v.any()),
        heads: v.optional(v.array(positionsValidator())),
        ids: v.optional(v.array(positionsValidator())),
      }),
    ),
    refused: v.optional(v.literal(true)),
    cap: v.optional(v.string()),
    upTo: v.optional(v.int64()),
    rendered: v.optional(v.array(cutValidator())),
    held: v.optional(
      v.union(
        v.object({ value: v.optional(v.any()) }),
        v.object({ digest: v.string(), unmoved: v.boolean() }),
      ),
    ),
  });

const startValidator = () =>
  v.object({
    field: v.string(),
    owner: ownerValidator(),
    kind: v.any(),
    written: v.optional(v.any()),
    digest: v.string(),
    ids: v.optional(v.array(positionsValidator())),
  });

export const tailsValidator = () => v.array(v.object({ field: v.string(), tail: tailValidator() }));

export const pushedValidator = () =>
  v.object({
    writer: v.bytes(),
    identity: v.optional(v.string()),
    root: v.string(),
    envelope: envelopeValidator(),
    clock: v.number(),
    minted: v.number(),
    chain: v.optional(v.bytes()),
    stamp: v.optional(v.number()),
    low: v.optional(v.number()),
    from: v.optional(v.number()),
    rows: v.array(v.bytes()),
    acked: v.number(),
    epoch: epochValidator(),
    outcome: settledValidator(),
    effects: v.optional(effectsValidator()),
    /** The tables of its inserts whose rows file their lineage (`insertions`); each insert's
     * row is what `effects.inserts` names by its place in `envelope.inserts`. */
    filed: v.array(v.string()),
    /** The audience rows whose membership row the record inserted naming its own caller, the
     * application's join of the invite that caller filed there (docs/spec/sync/keys.yaml,
     * Invited). */
    admits: v.optional(
      v.array(v.object({ principal: v.string(), table: v.string(), row: v.string() })),
    ),
    seq: v.number(),
    fields: v.array(writeValidator()),
    rendering: v.boolean(),
    beyond: v.optional(beyondValidator()),
    fence: pagedValidator(rowValidator()),
    bump: pagedValidator(rowValidator()),
    adopted: v.array(
      v.object({
        field: v.string(),
        owner: ownerValidator(),
        kind: v.any(),
        step: stepValidator(),
      }),
    ),
    /** Each log-kind field of a row the record inserted whose value holds an item without an
     * `_id`, started in the push's transaction from the empty value (docs/spec/fields/merge.yaml,
     * Assigned). */
    starts: v.optional(v.array(startValidator())),
    /** Its room frames, claims, plain units and sealed roots (docs/spec/sync/peers.yaml, Ranked). */
    room: v.optional(roomPushValidator()),
  });
