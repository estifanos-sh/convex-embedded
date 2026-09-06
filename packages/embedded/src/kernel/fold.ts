/**
 * The full fold base: everything one confirmed cut of a field commits to.
 *
 * A base is selectable only when it is self-contained — its feed prefix is contiguous through the
 * cut, its clock witness recomputes the context root, its settlement holds exactly the members
 * through that cut, and every referenced node resolves. The semantic root is the single value that
 * says so, which is what lets a replica install a base without re-reading the history behind it.
 */

import { concat, hex } from "./identity.js";
import { encodeNodeRef, type NodeRef } from "./node.js";
import { encoder, raw, sha256, u8, u64be } from "./page.js";

export type RestoreOrigin = {
  readonly revId: string;
  readonly sourceEpoch: string;
  readonly sourceThroughCommitTs: string | null;
  readonly sourceEntryCount: string;
  readonly sourcePrefixDigestHex: string;
  readonly sourceContextRootHex: string;
  readonly sourceClockRoot: NodeRef;
  readonly sourceStateRoot: NodeRef;
  readonly sourcePageDirectoryRoot: NodeRef;
  readonly sourceOrderDirectoryRoot: NodeRef;
  readonly sourceSettlementRoot: NodeRef;
  readonly sourceMaximumHeight: string;
  readonly sourceRetentionRootHex: string;
  readonly sourceSemanticRootHex: string;
};

const i64 = (value: bigint): Uint8Array => u64be(BigInt.asUintN(64, value));

/** A nullable commit timestamp: a tag, and the value only when there is one. */
const nullableCommitTs = (value: string | null): Uint8Array =>
  value === null ? u8(0) : concat(u8(1), i64(BigInt(value)));

/**
 * What a restored epoch inherits from the revision it was restored from.
 *
 * The whole source base is named, not just the revision id: a restore reuses that base's nodes
 * byte for byte, so the origin has to pin exactly which base was reused. Naming only the revision
 * would leave the reused state unidentified if that revision were later removed.
 */
export const restoreOriginBytes = (origin: RestoreOrigin): Uint8Array => {
  const revId = encoder.encode(origin.revId);
  return concat(
    Uint8Array.of((revId.length >>> 8) & 0xff, revId.length & 0xff),
    revId,
    u64be(BigInt(origin.sourceEpoch)),
    nullableCommitTs(origin.sourceThroughCommitTs),
    u64be(BigInt(origin.sourceEntryCount)),
    raw(origin.sourcePrefixDigestHex),
    raw(origin.sourceContextRootHex),
    encodeNodeRef(origin.sourceClockRoot),
    encodeNodeRef(origin.sourceStateRoot),
    encodeNodeRef(origin.sourcePageDirectoryRoot),
    encodeNodeRef(origin.sourceOrderDirectoryRoot),
    encodeNodeRef(origin.sourceSettlementRoot),
    u64be(BigInt(origin.sourceMaximumHeight)),
    raw(origin.sourceRetentionRootHex),
    raw(origin.sourceSemanticRootHex),
  );
};

/**
 * Epoch retention: the one schema root's kind, and where the epoch came from.
 *
 * Deliberately narrow. Revision pins, active-origin pins, replica acknowledgements and other
 * mutable owners are excluded, because they change without a feed entry — and a root identified by
 * one feed cut cannot depend on something that moves underneath it.
 */
export const retentionPreimage = (
  scope: Uint8Array,
  rootKind: number,
  origin: RestoreOrigin | null,
): Uint8Array =>
  concat(
    encoder.encode("convex-crdt/epoch-retention/v1\0"),
    scope,
    u8(rootKind),
    origin === null ? u8(0) : concat(u8(1), restoreOriginBytes(origin)),
  );

export const retentionRoot = async (
  scope: Uint8Array,
  rootKind: number,
  origin: RestoreOrigin | null,
): Promise<string> => hex(await sha256(retentionPreimage(scope, rootKind, origin)));

export type FoldBase = {
  readonly throughCommitTs: string | null;
  readonly entryCount: string;
  readonly prefixDigestHex: string;
  readonly contextRootHex: string;
  readonly clockRoot: NodeRef;
  readonly maximumHeight: string;
  readonly stateRoot: NodeRef;
  readonly pageDirectoryRoot: NodeRef;
  readonly orderDirectoryRoot: NodeRef;
  readonly settlementRoot: NodeRef;
};

/**
 * The composed semantic root.
 *
 * Order matters and every part is fixed-width or length-framed, so two different bases can never
 * hash alike by one part absorbing another's bytes. The clock witness and maximum height sit
 * beside the context root because the root alone does not prove which clock produced it.
 */
export const semanticPreimage = (
  scope: Uint8Array,
  base: FoldBase,
  retentionRootHex: string,
): Uint8Array =>
  concat(
    encoder.encode("convex-crdt/full-fold-base/v1\0"),
    scope,
    nullableCommitTs(base.throughCommitTs),
    u64be(BigInt(base.entryCount)),
    raw(base.prefixDigestHex),
    raw(base.contextRootHex),
    encodeNodeRef(base.clockRoot),
    u64be(BigInt(base.maximumHeight)),
    encodeNodeRef(base.stateRoot),
    encodeNodeRef(base.pageDirectoryRoot),
    encodeNodeRef(base.orderDirectoryRoot),
    encodeNodeRef(base.settlementRoot),
    raw(retentionRootHex),
  );

export const semanticRoot = async (
  scope: Uint8Array,
  base: FoldBase,
  retentionRootHex: string,
): Promise<string> => hex(await sha256(semanticPreimage(scope, base, retentionRootHex)));
