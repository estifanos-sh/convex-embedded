import { type Infer, v } from "convex/values";

import {
  birthValidator,
  effectsValidator,
  epochValidator,
  keyedValidator,
  settledValidator,
} from "./sequenced/answers";
import { envelopeValidator } from "./sequenced/claim";
import { cutValidator } from "./sequenced/cut";
import { positionsValidator } from "./sequenced/lineage";
import { showsValidator } from "./sequenced/shows";
import { tailValidator } from "./sequenced/tail";
import { roomPushValidator } from "./room";
import { sendersValidator } from "./senders";
import { appendValidator } from "./keyring";
import { stoodValidator } from "./carrier";
import { pagedValidator } from "../server/paged";
import type { Hold } from "../../../../docs/spec/fields/log.yaml";

export const ownerValidator = () =>
  v.object({ table: v.string(), rowId: v.string(), name: v.string() });

export const stepValidator = () =>
  v.object({ digest: showsValidator(), row: v.optional(v.bytes()) });

/** {@link Hold} */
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
        /** docs/spec/fields/log.yaml, Stated: the record is filed in its second form. */
        second: v.optional(v.literal(true)),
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
    /** docs/spec/sync/peers.yaml, Moved */
    moved: v.optional(v.object({ from: v.number(), succeeds: v.string() })),
    rows: v.array(v.bytes()),
    keyed: v.optional(keyedValidator()),
    acked: v.number(),
    epoch: epochValidator(),
    outcome: settledValidator(),
    effects: v.optional(effectsValidator()),
    /** docs/spec/fields/lineage.yaml, Filed */
    filed: v.array(v.string()),
    /** docs/spec/sync/keys.yaml, Invited */
    admits: v.optional(
      v.array(v.object({ principal: v.string(), table: v.string(), row: v.string() })),
    ),
    /** docs/spec/sync/keys.yaml, Borne */
    roots: v.optional(v.array(appendValidator())),
    /** docs/spec/sync/keys.yaml, Borne */
    stood: v.optional(v.array(stoodValidator())),
    seq: v.number(),
    fields: v.array(writeValidator()),
    rendering: v.boolean(),
    /** docs/spec/fields/log.yaml, Settled */
    beyond: v.optional(beyondValidator()),
    adopted: v.array(
      v.object({
        field: v.string(),
        owner: ownerValidator(),
        kind: v.any(),
        step: stepValidator(),
      }),
    ),
    /** docs/spec/fields/merge.yaml, Assigned */
    starts: v.optional(v.array(startValidator())),
    /** docs/spec/fields/feeds.yaml, Birth: each row the run inserted, digested as the run left it. */
    births: v.optional(pagedValidator(birthValidator())),
    /** docs/spec/sync/peers.yaml, Headed */
    room: v.optional(roomPushValidator()),
    /** docs/spec/sync/keys.yaml, Withheld; docs/spec/fields/sealed.yaml, Audience */
    senders: sendersValidator(),
    /** docs/spec/sync/keys.yaml, Resealed */
    principal: v.optional(v.string()),
    /** docs/spec/sync/keys.yaml, Resealed */
    resealed: v.optional(v.array(v.string())),
  });
