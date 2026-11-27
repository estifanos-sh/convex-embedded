import { type Infer, v } from "convex/values";

import { Hasher, Hex } from "../../lib/digest";
import { Domain } from "../../lib/domain";
import { Writer } from "../../lib/writer";
import { Bytes } from "./bytes";
import type { Claim as ClaimLaw } from "../../../../../docs/spec/mutations/admission.yaml";

/** What a push carries of the mutation a record ran, which its claim names. */
export const envelopeValidator = () =>
  v.object({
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
export type Envelope = Infer<ReturnType<typeof envelopeValidator>>;

/** {@link ClaimLaw} */
export class Claim {
  static of(this: void, push: Envelope, rows: readonly ArrayBuffer[]): string {
    const text = (part: string) => new TextEncoder().encode(part);
    const value = (part: unknown) => Writer.encode((out) => out.value(part));
    const hasher = new Hasher(Domain.RECORD_CLAIM)
      .bytes(text(push.deployment))
      .bytes(text(push.replicaId))
      .fixed(Bytes.u64(push.mutationId))
      .bytes(text(push.logicalFingerprint))
      .bytes(text(push.runtime))
      .bytes(text(push.functionName))
      .bytes(value(push.args))
      .bytes(value(push.idPaths))
      .fixed(Bytes.u64(push.mutationTime))
      .bytes(Bytes.of(push.randomSeed))
      .bytes(value(push.localSchedules))
      .bytes(value(push.uploads))
      .bytes(value(push.revisionCheckpoints))
      .bytes(value(push.inserts));
    for (const row of rows) hasher.bytes(Bytes.of(row));
    return Hex.encode(hasher.finish());
  }
}
