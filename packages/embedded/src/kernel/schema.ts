import { defineSchema, defineTable } from "convex/server";
import { v } from "convex/values";

import {
  boundedString,
  crdtKindValidator,
  feedMemberValidator,
  feedPrefixValidator,
  fieldLineagePreimageValidator,
  groupOutcomeValidator,
  hex32,
  hex48,
  hex64,
  nodeRefValidator,
  outerSettlementValidator,
  physicalNodePresenceValidator,
  rootPinLifecycleValidator,
  rootPinOwnerValidator,
  u64Hex16,
} from "./model";

/**
 * The codec-one native component schema: the exact 15 tables and 26 indexes
 * `law:crdt-native-schema-v1` names, executed rather than described.
 *
 * `tests/native/schema.ts` compares this against `hosted/native-component.json#schema` table by
 * table and index by index, so the two cannot drift. Where a contract type is a refinement — hex,
 * a bounded string, a `u64` in its 16-character spelling — it stores through the projection the
 * contract registers and the refinement is admission's job, never the column's.
 */
export default defineSchema({
  mutations: defineTable({
    identity: v.string(),
    mutationId: v.string(),
    replayId: v.string(),
    fingerprint: hex64,
    logicalFingerprint: hex64,
    settlement: outerSettlementValidator,
    settledAt: v.number(),
    acknowledgedAt: v.optional(v.commitTs()),
  })
    .index("by_identity_mutation", ["identity", "mutationId"])
    .index("by_identity_replay", ["identity", "replayId"])
    .index("by_identity_settledAt", ["identity", "settledAt"]),

  replays: defineTable({
    tokenHash: hex64,
    clientId: v.string(),
    requestId: v.string(),
    functionName: v.string(),
    mutationId: v.string(),
    replayId: v.string(),
    fingerprint: hex64,
    acknowledgeReplayId: v.optional(v.string()),
    mutationSettlementId: v.optional(v.id("mutations")),
    expiresAt: v.number(),
    consumedAt: v.optional(v.number()),
  })
    .index("by_tokenHash", ["tokenHash"])
    .index("by_client_request_function", ["clientId", "requestId", "functionName"])
    .index("by_expiresAt", ["expiresAt"]),

  crdtFields: defineTable({
    table: boundedString,
    rowId: v.string(),
    field: boundedString,
    lineageKey: hex64,
    lineagePreimage: fieldLineagePreimageValidator,
    lineageKind: v.union(v.literal("final"), v.literal("provisional")),
    kind: crdtKindValidator,
    activeEpoch: u64Hex16,
    lifecycle: v.union(
      v.object({ kind: v.literal("active") }),
      v.object({ kind: v.literal("detached") }),
      v.object({
        kind: v.literal("restoring"),
        revisionFieldId: v.id("revisionFields"),
        targetEpoch: u64Hex16,
      }),
    ),
  })
    .index("by_address", ["table", "rowId", "field"])
    .index("by_lineage", ["lineageKey"]),

  crdtLineageAliases: defineTable({
    aliasKey: hex64,
    preimage: fieldLineagePreimageValidator,
    state: v.union(
      v.object({ kind: v.literal("mapped"), targetLineageKey: hex64 }),
      v.object({ kind: v.literal("tombstone"), retiredByOuterOwner: hex64 }),
    ),
  }).index("by_alias", ["aliasKey"]),

  crdtActorBindings: defineTable({
    lineageKey: hex64,
    actor: hex32,
    identityKey: hex64,
  }).index("by_lineage_actor", ["lineageKey", "actor"]),

  crdtActorClocks: defineTable({
    lineageKey: hex64,
    epoch: u64Hex16,
    actor: hex32,
    admittedCounter: u64Hex16,
    maximumHeight: u64Hex16,
    contextRootHash: hex64,
  }).index("by_lineage_epoch_actor", ["lineageKey", "epoch", "actor"]),

  crdtGroups: defineTable({
    lineageKey: hex64,
    epoch: u64Hex16,
    groupId: hex48,
    actor: hex32,
    counter: u64Hex16,
    outerOwner: hex64,
    causalHeight: u64Hex16,
    authorContextRootHash: hex64,
    // The structural u32 domain, stored in a safe int64 column. Admission enforces the 262,144-byte
    // ceiling separately, and refuses a larger context-free request before identity publication.
    canonicalGroupLength: v.int64(),
    groupFingerprint: hex64,
    outcome: groupOutcomeValidator,
    capsuleRef: nodeRefValidator,
  }).index("by_lineage_group", ["lineageKey", "groupId"]),

  crdtFeedEntries: defineTable({
    lineageKey: hex64,
    epoch: u64Hex16,
    // Resolved from `ctx.db.vars.commitTs` at commit. Never compared, serialized, or used as an
    // index bound inside the writing mutation.
    committedAt: v.commitTs(),
    outerOwner: hex64,
    members: v.array(feedMemberValidator),
  }).index("by_lineage_epoch_committedAt", ["lineageKey", "epoch", "committedAt"]),

  crdtContextPublications: defineTable({
    lineageKey: hex64,
    epoch: u64Hex16,
    contextRootHash: hex64,
    clockRoot: nodeRefValidator,
    maximumHeight: u64Hex16,
  }).index("by_lineage_epoch_root", ["lineageKey", "epoch", "contextRootHash"]),

  crdtNodes: defineTable({
    lineageKey: hex64,
    ownerEpoch: u64Hex16,
    logicalNodeKey: hex64,
    fromCommitTs: v.commitTs(),
    throughCommitTs: v.optional(v.commitTs()),
    presence: physicalNodePresenceValidator,
  })
    // Non-unique by design: duplicate copies can never make valid state unreadable, so a reader
    // takes one and verifies its bytes against the complete NodeRef rather than deduplicating.
    .index("by_ref", [
      "lineageKey",
      "presence.kind",
      "presence.family",
      "presence.codec",
      "presence.canonicalLength",
      "presence.rootHash",
    ])
    .index("by_logical_version", ["lineageKey", "ownerEpoch", "logicalNodeKey", "fromCommitTs"]),

  crdtReplicaFields: defineTable({
    replicaId: v.string(),
    lineageKey: hex64,
    epoch: u64Hex16,
    confirmed: feedPrefixValidator,
    workingContextRootHash: hex64,
    workingStateRoot: nodeRefValidator,
    workingPageDirectoryRoot: nodeRefValidator,
    workingOrderDirectoryRoot: nodeRefValidator,
  })
    .index("by_replica_lineage_epoch", ["replicaId", "lineageKey", "epoch"])
    .index("by_lineage_epoch_confirmedThrough", [
      "lineageKey",
      "epoch",
      "confirmed.throughCommitTs",
    ]),

  crdtReplicaAhead: defineTable({
    replicaFieldId: v.id("crdtReplicaFields"),
    groupId: hex48,
    groupIdRef: v.id("crdtGroups"),
    feedEntryId: v.optional(v.id("crdtFeedEntries")),
  })
    .index("by_replicaField_group", ["replicaFieldId", "groupId"])
    .index("by_group", ["groupIdRef"]),

  crdtCheckpoints: defineTable({
    lineageKey: hex64,
    epoch: u64Hex16,
    // Optional so a restored count-zero base stays discoverable through this index.
    throughCommitTs: v.optional(v.commitTs()),
    baseKind: v.union(v.literal("genesis"), v.literal("confirmed"), v.literal("restored")),
    entryCount: u64Hex16,
    prefixDigest: hex64,
    contextRootHash: hex64,
    clockRoot: nodeRefValidator,
    maximumHeight: u64Hex16,
    stateRoot: nodeRefValidator,
    pageDirectoryRoot: nodeRefValidator,
    orderDirectoryRoot: nodeRefValidator,
    settlementRoot: nodeRefValidator,
    retentionRoot: hex64,
    semanticRoot: hex64,
  }).index("by_lineage_epoch_through", ["lineageKey", "epoch", "throughCommitTs"]),

  crdtRootPins: defineTable({
    lineageKey: hex64,
    ownerEpoch: u64Hex16,
    throughCommitTs: v.optional(v.commitTs()),
    owner: rootPinOwnerValidator,
    lifecycle: rootPinLifecycleValidator,
    rootLogicalNodeKey: hex64,
    root: nodeRefValidator,
  })
    .index("by_owner", ["lineageKey", "ownerEpoch", "owner.kind", "owner.ownerId"])
    .index("by_cut", ["lineageKey", "ownerEpoch", "throughCommitTs"])
    .index("by_root", ["root.family", "root.codec", "root.canonicalLength", "root.rootHash"]),

  revisionFields: defineTable({
    revId: v.string(),
    field: boundedString,
    kind: crdtKindValidator,
    lineageKey: hex64,
    sourceEpoch: u64Hex16,
    throughCommitTs: v.optional(v.commitTs()),
    entryCount: u64Hex16,
    prefixDigest: hex64,
    contextRootHash: hex64,
    clockRoot: nodeRefValidator,
    maximumHeight: u64Hex16,
    stateRoot: nodeRefValidator,
    pageDirectoryRoot: nodeRefValidator,
    orderDirectoryRoot: nodeRefValidator,
    settlementRoot: nodeRefValidator,
    retentionRoot: hex64,
    semanticRoot: hex64,
  })
    .index("by_rev_field", ["revId", "field"])
    .index("by_lineage_source", ["lineageKey", "sourceEpoch", "throughCommitTs"]),
});
