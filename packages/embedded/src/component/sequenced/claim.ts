import { type Infer, v } from "convex/values";

import { Hasher, Hex } from "../../lib/digest";
import { Domain } from "../../lib/domain";
import { Writer } from "../../lib/writer";
import { u64 } from "./bytes";
import { Mentions } from "./mentions";
import { Paged } from "../../server/paged";
import type { Keyed } from "./answers";
import type {
  Claim as ClaimLaw,
  Reminted,
} from "../../../../../docs/spec/mutations/admission.yaml";

export const envelopeValidator = () =>
  v.object({
    replicaId: v.string(),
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
    inserts: v.string(),
  });
export type Envelope = Infer<ReturnType<typeof envelopeValidator>>;

/** {@link ClaimLaw} */
export function claimedMints(envelope: Envelope): Map<string, string> {
  return new Map([
    ...new Mentions(envelope.args).minted,
    ...new Mentions(envelope.revisionCheckpoints).minted,
  ]);
}

/** {@link ClaimLaw} */
export function claimedEnvelope(envelope: Envelope, hosted: ReadonlyMap<string, string>): Envelope {
  return {
    ...envelope,
    args: new Mentions(envelope.args).respell(hosted),
    revisionCheckpoints: new Mentions(envelope.revisionCheckpoints).respell(hosted),
  };
}

/** {@link ClaimLaw} */
export function claimedRows(pushed: {
  readonly fields: readonly { readonly row: ArrayBuffer }[];
}): ArrayBuffer[] {
  return pushed.fields.map(({ row }) => row);
}

/** {@link Reminted} */
export function keyedRows(pushed: {
  readonly held?:
    | readonly {
        readonly field: string;
        readonly rows: readonly {
          readonly address: readonly string[];
          readonly row: ArrayBuffer;
        }[];
      }[]
    | undefined;
}): Keyed | undefined {
  const entries = (pushed.held ?? []).flatMap(({ field, rows }, at) =>
    rows.map(({ address, row }) => ({ at, field, address: [...address], row })),
  );
  return entries.length === 0 ? undefined : Paged.encode(entries);
}

/** {@link Reminted} */
export function keptRows(pushed: Parameters<typeof keyedRows>[0]): { keyed?: Keyed } {
  const keyed = keyedRows(pushed);
  return keyed === undefined ? {} : { keyed };
}

export function claimDigest(push: Envelope, rows: readonly ArrayBuffer[]): string {
  const text = (part: string) => new TextEncoder().encode(part);
  const value = (part: unknown) => Writer.encode((out) => out.value(part));
  const hasher = new Hasher(Domain.RECORD_CLAIM)
    .bytes(text(push.replicaId))
    .fixed(u64(push.mutationId))
    .bytes(text(push.logicalFingerprint))
    .bytes(text(push.runtime))
    .bytes(text(push.functionName))
    .bytes(value(push.args))
    .bytes(value(push.idPaths))
    .fixed(u64(push.mutationTime))
    .bytes(new Uint8Array(push.randomSeed))
    .bytes(value(push.localSchedules))
    .bytes(value(push.uploads))
    .bytes(value(push.revisionCheckpoints))
    .bytes(value(push.inserts));
  for (const row of rows) hasher.bytes(new Uint8Array(row));
  return Hex.encode(hasher.finish());
}
