import { type Infer, v } from "convex/values";

import {
  birthValidator,
  effectsValidator,
  epochValidator,
  keyedValidator,
  settledValidator,
} from "./sequenced/answers";
import { envelopeValidator } from "./sequenced/claim";
import { roomPushValidator } from "./room";
import { sendersValidator } from "./senders";
import { appendValidator } from "./keyring";
import { stoodValidator } from "./carrier";
import { pagedValidator } from "../server/paged";
import type { Hold } from "../../../../docs/spec/fields/log.yaml";

/** {@link Hold} */
export const beyondValidator = () =>
  v.object({ plain: v.number(), deleted: v.number(), files: v.number(), removed: v.number() });
export type Beyond = Infer<ReturnType<typeof beyondValidator>>;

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
    /** docs/spec/sync/keys.yaml, Borne */
    sealing: v.optional(v.array(v.string())),
    seq: v.number(),
    rendering: v.boolean(),
    /** docs/spec/fields/log.yaml, Settled */
    beyond: v.optional(beyondValidator()),
    /** docs/spec/fields/feeds.yaml, Birth */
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
