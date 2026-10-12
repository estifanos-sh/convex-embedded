import { type Infer, v } from "convex/values";

import { Hasher, Hex } from "../../lib/digest";
import { Domain } from "../../lib/domain";
import { Writer } from "../../lib/writer";
import { Bytes } from "./bytes";

/** What a push carries of the mutation a record ran (protocol §3.1), which its claim names. */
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

/** One field a record writes: its reference, the seq it was authored on, and its ops. */
export interface Written {
  readonly fieldRef: string;
  readonly base: number;
  readonly ops: Uint8Array;
}

/**
 * A record's claim (protocol §P6): the `record-claim` digest of everything the record means, so a
 * resend of one counter with other content is told apart from a resend of the same. The fields
 * enter in `fieldRef` byte order, so two encodings of one record give one claim; the capability
 * and the reserved signature are not part of what a record means and stay out.
 */
export class Claim {
  static of(this: void, push: Envelope, fields: readonly Written[]): string {
    const value = (part: unknown) => Writer.encode((out) => out.value(part));
    const hasher = new Hasher(Domain.RECORD_CLAIM)
      .text(push.deployment)
      .text(push.replicaId)
      .fixed(Bytes.u64(push.mutationId))
      .text(push.logicalFingerprint)
      .text(push.runtime)
      .text(push.functionName)
      .bytes(value(push.args))
      .bytes(value(push.idPaths))
      .fixed(Bytes.u64(push.mutationTime))
      .bytes(Bytes.of(push.randomSeed))
      .bytes(value(push.localSchedules))
      .bytes(value(push.uploads))
      .bytes(value(push.revisionCheckpoints))
      .bytes(value(push.inserts));
    const encoder = new TextEncoder();
    const ordered = fields
      .map((field) => ({ ...field, ref: encoder.encode(field.fieldRef) }))
      .sort((a, b) => Claim.#compare(a.ref, b.ref));
    const count = new Uint8Array(4);
    new DataView(count.buffer).setUint32(0, ordered.length);
    hasher.fixed(count);
    for (const field of ordered)
      hasher.bytes(field.ref).fixed(Bytes.u64(field.base)).bytes(field.ops);
    return Hex.encode(hasher.finish());
  }

  static #compare(this: void, a: Uint8Array, b: Uint8Array): number {
    for (let at = 0; at < Math.min(a.length, b.length); at += 1)
      if (a[at] !== b[at]) return (a[at] ?? 0) - (b[at] ?? 0);
    return a.length - b.length;
  }
}
