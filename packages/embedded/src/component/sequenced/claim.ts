import { type Infer, v } from "convex/values";

import { Hex } from "../../lib/digest";
import { Writer } from "../../lib/writer";
import { recordClaim } from "../../sequence/claim";
import type { Record } from "../../sequence/op";
import { Bytes } from "./bytes";
import type { Claim as ClaimLaw } from "../../../../../docs/spec/mutations/admission.yaml";

/** What a push carries of the mutation a record ran, which its claim names. */
export const envelopeValidator = v.object({
  deployment: v.string(),
  replicaId: v.string(),
  /** The replica's one counter across its fields: the record's. */
  mutationId: v.number(),
  logicalFingerprint: v.string(),
  runtime: v.string(),
  functionName: v.string(),
  args: v.any(),
  idPaths: v.any(),
  mutationTime: v.number(),
  randomSeed: v.bytes(),
  localSchedules: v.any(),
  uploads: v.any(),
  revisionCheckpoints: v.any(),
  inserts: v.any(),
});
export type Envelope = Infer<typeof envelopeValidator>;

/**
 * A record's claim ({@link ClaimLaw}): the engine's `record-claim` digest
 * (`recordClaim`) of the record and the push's envelope, each `Bytes(x)` part the shipped strict
 * codec's encoding of its value, so a resend of one counter with other content is told apart from a
 * resend of the same.
 */
export class Claim {
  static of(this: void, push: Envelope, record: Record): string {
    const text = (part: string) => new TextEncoder().encode(part);
    const value = (part: unknown) => Writer.encode((out) => out.value(part));
    return Hex.encode(
      recordClaim(
        {
          deployment: text(push.deployment),
          replica: text(push.replicaId),
          mutation: push.mutationId,
          fingerprint: text(push.logicalFingerprint),
          runtime: text(push.runtime),
          function: text(push.functionName),
          args: value(push.args),
          idPaths: value(push.idPaths),
          time: push.mutationTime,
          seed: Bytes.of(push.randomSeed),
          schedules: value(push.localSchedules),
          uploads: value(push.uploads),
          revisions: value(push.revisionCheckpoints),
          inserts: value(push.inserts),
        },
        record,
      ),
    );
  }
}
