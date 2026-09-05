import { v } from "convex/values";

/**
 * Shared validators for the native CRDT kernel's storage.
 *
 * Every refined scalar in the contract — `hex64`, `hex48`, `hex32`, `u64Hex16`, and the bounded
 * strings — stores through `v.string()`, and every bounded integer through `v.int64()`. That is the
 * storage projection the contract registers, and `law:crdt-native-schema-v1` is explicit that it
 * proves nothing: a stored `v.string()` is never evidence of valid hex, so admission enforces
 * every spelling, length, range, and cardinality refinement separately. These names exist so the
 * schema reads as the contract does, not so the column can be trusted.
 */
export const hex64 = v.string();
export const hex48 = v.string();
export const hex32 = v.string();
export const u64Hex16 = v.string();
export const boundedString = v.string();

/** `nodeRefV1` — the content identity every root, edge, and pin stores instead of a document id. */
export const nodeRefValidator = v.object({
  family: v.int64(),
  codec: v.int64(),
  canonicalLength: v.int64(),
  rootHash: hex64,
});

/** The six codes a newly durable rejected group may carry; `identityConflict` is outer-only. */
export const durableGroupRejectionValidator = v.union(
  v.literal("staleEpoch"),
  v.literal("limitExceeded"),
  v.literal("dependencyRejected"),
  v.literal("dependencyExcluded"),
  v.literal("invalidGroup"),
  v.literal("bundleRejected"),
);

/**
 * The `applied` arm's payload is `groupKind`, not `kind`. The contract wrote both as `kind`, which
 * cannot be built: `kind` is the discriminator every other union here uses and two of them index it
 * (`owner.kind`, `rootPins.by_owner`; `presence.kind`, `crdtNodes.by_ref`), so the discriminator
 * name is load-bearing and the arm's own payload is not. Renaming the payload was the smaller move
 * and the notation was corrected with it.
 */
export const groupOutcomeValidator = v.union(
  v.object({
    kind: v.literal("applied"),
    groupKind: v.union(v.literal("ordinary"), v.literal("visibility")),
  }),
  v.object({ kind: v.literal("rejected"), code: durableGroupRejectionValidator }),
);

export const feedMemberValidator = v.object({
  groupId: hex48,
  disposition: groupOutcomeValidator,
  capsuleRef: nodeRefValidator,
});

export const feedPrefixValidator = v.object({
  throughCommitTs: v.optional(v.commitTs()),
  entryCount: u64Hex16,
  prefixDigest: hex64,
  contextRootHash: hex64,
  stateRoot: nodeRefValidator,
  pageDirectoryRoot: nodeRefValidator,
  orderDirectoryRoot: nodeRefValidator,
});

export const settledGroupOwnershipValidator = v.object({
  lineageKey: hex64,
  epoch: u64Hex16,
  groupId: hex48,
  groupFingerprint: hex64,
});

const outerSettlementArm = (kind: string, payload: "result" | "error") =>
  v.object({
    kind: v.literal(kind),
    ...(payload === "result" ? { result: v.any() } : { error: v.any() }),
    crdt: v.array(settledGroupOwnershipValidator),
  });

export const outerSettlementValidator = v.union(
  outerSettlementArm("applied", "result"),
  outerSettlementArm("conflict", "error"),
  outerSettlementArm("rejected", "error"),
  outerSettlementArm("rebase", "error"),
);

/**
 * `law:crdt-native-schema-v1` fixes the two owners exactly: a revision names its own string id, and
 * an active origin names a `crdtFields` row.
 */
export const rootPinOwnerValidator = v.union(
  v.object({ kind: v.literal("revision"), ownerId: v.string() }),
  v.object({ kind: v.literal("activeOrigin"), ownerId: v.id("crdtFields") }),
);

export const physicalNodePresenceValidator = v.union(
  v.object({
    kind: v.literal("present"),
    family: v.int64(),
    codec: v.int64(),
    canonicalLength: v.int64(),
    rootHash: hex64,
    bytes: v.bytes(),
  }),
  v.object({ kind: v.literal("tombstone") }),
);

/** The removal cursor is a canonical postorder stack, bounded at the registered 528 frames. */
export const rootPinLifecycleValidator = v.union(
  v.object({ kind: v.literal("retained") }),
  v.object({
    kind: v.literal("removing"),
    stack: v.array(
      v.object({ logicalNodeKey: hex64, node: nodeRefValidator, nextChild: v.int64() }),
    ),
  }),
);

/**
 * The exact structured preimage, retained beside the digest. A matching digest without a matching
 * kind and body is a storage invariant failure, never permission to trust a caller's label.
 */
export const fieldLineagePreimageValidator = v.union(
  v.object({
    kind: v.literal("final"),
    table: boundedString,
    hostedRowId: v.string(),
    field: boundedString,
  }),
  v.object({ kind: v.literal("provisional"), digestHex: hex64 }),
);

export const crdtKindValidator = v.union(
  v.literal("register"),
  v.literal("count"),
  v.literal("set"),
  v.literal("map"),
  v.literal("sequence"),
  v.literal("text"),
  v.literal("tree"),
);
