/**
 * A record's claim ({@link ClaimLaw}): the one digest a ledger receipt is reserved and
 * settled by, under the registered `record-claim` domain, over exactly what the record means.
 * `cap`, a refreshable token, and the reserved `authSig` are not in it; its fields enter in
 * `fieldRef` byte order, so two encodings of one record give one claim. Every `Bytes(x)` part is
 * the shipped strict codec's encoding, which its caller hands over. `crates/sequence/src/claim.rs`
 * derives the same digest.
 */
import { Hasher } from "../lib/digest";
import { Domain } from "../lib/domain";
import { editsBytes, type Record } from "./op";
import { Values } from "./values";
import type { Claim as ClaimLaw } from "../../../../docs/spec/mutations/admission.yaml";

/** What a replay's record means beside its fields: the mutation it replays and how. */
export interface Claim {
  readonly deployment: Uint8Array;
  readonly replica: Uint8Array;
  readonly mutation: number;
  readonly fingerprint: Uint8Array;
  readonly runtime: Uint8Array;
  readonly function: Uint8Array;
  readonly args: Uint8Array;
  readonly idPaths: Uint8Array;
  readonly time: number;
  readonly seed: Uint8Array;
  readonly schedules: Uint8Array;
  readonly uploads: Uint8Array;
  readonly revisions: Uint8Array;
  readonly inserts: Uint8Array;
}

function u64(value: number): Uint8Array {
  const out = new Uint8Array(8);
  new DataView(out.buffer).setBigUint64(0, BigInt(value));
  return out;
}

/** The claim of `record`, the replay `claim` names. */
export function recordClaim(claim: Claim, record: Record): Uint8Array {
  const count = new Uint8Array(4);
  new DataView(count.buffer).setUint32(0, record.fields.length);
  const hasher = new Hasher(Domain.RECORD_CLAIM)
    .bytes(claim.deployment)
    .bytes(claim.replica)
    .fixed(u64(claim.mutation))
    .bytes(claim.fingerprint)
    .bytes(claim.runtime)
    .bytes(claim.function)
    .bytes(claim.args)
    .bytes(claim.idPaths)
    .fixed(u64(claim.time))
    .bytes(claim.seed)
    .bytes(claim.schedules)
    .bytes(claim.uploads)
    .bytes(claim.revisions)
    .bytes(claim.inserts)
    .fixed(count);
  const fields = [...record.fields].sort((a, b) => Values.bytes(a.field, b.field));
  for (const write of fields)
    hasher.bytes(write.field).fixed(u64(write.base)).bytes(editsBytes(write.edits));
  return hasher.finish();
}
