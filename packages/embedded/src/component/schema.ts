import { defineSchema, defineTable } from "convex/server";
import { v } from "convex/values";

import {
  crdtEffectValidator,
  crdtEffectReferenceValidator,
  crdtKindValidator,
  insertRefValidator,
  readWitnessValidator,
  revisionCheckpointReferenceValidator,
  settlementValidator,
} from "./model";
import { CURRENT_WIRE_CONTRACT_ID } from "../contract/wire";

const runtimeValidator = v.object({
  schemaHash: v.string(),
  moduleGraphHash: v.string(),
  contractId: v.literal(CURRENT_WIRE_CONTRACT_ID),
});
const storedRuntimeValidator = runtimeValidator;
const clientFields = {
  clientId: v.string(),
  /** The device store's own CRDT peer: one stable author for every scalar field effect. */
  peerId: v.optional(v.string()),
  /**
   * Additional peers this client owns. An application-owned `LoroDoc` is an independent Loro
   * session with its own peer, so one client legitimately authors under one peer per live
   * structural document. The set is bounded and oldest-first, and every effect must name a peer
   * inside it, so a client still cannot mint operations under an arbitrary peer.
   */
  peerIds: v.optional(v.array(v.string())),
  schemaHash: v.string(),
  moduleGraphHash: v.string(),
  lastSeenAt: v.number(),
  lastPushAt: v.optional(v.number()),
  retired: v.boolean(),
  identity: v.optional(v.string()),
};

export default defineSchema({
  mutations: defineTable({
    clientId: v.string(),
    mutationId: v.string(),
    replayId: v.string(),
    fingerprint: v.string(),
    logicalFingerprint: v.string(),
    settlement: settlementValidator,
    settledAt: v.number(),
    // Acknowledgement is a fact about this exact replay row. A client-wide creation-time fence
    // can accidentally acknowledge another row written between two pushes.
    acknowledgedAt: v.optional(v.commitTs()),
    identity: v.optional(v.string()),
  })
    .index("by_clientid_and_mutationid", ["clientId", "mutationId"])
    .index("by_identity_and_mutationid", ["identity", "mutationId"])
    .index("by_identity_and_replayid", ["identity", "replayId"])
    .index("by_clientid_and_settledat", ["clientId", "settledAt"])
    .index("by_identity_and_settledat", ["identity", "settledAt"]),

  replays: defineTable({
    tokenHash: v.string(),
    kind: v.literal("push"),
    clientId: v.string(),
    requestId: v.string(),
    functionName: v.string(),
    mutationId: v.string(),
    replayId: v.string(),
    fingerprint: v.string(),
    logicalFingerprint: v.string(),
    runtime: storedRuntimeValidator,
    acknowledgeReplayId: v.optional(v.string()),
    resultHash: v.string(),
    mutationTime: v.number(),
    randomSeed: v.string(),
    reads: v.array(readWitnessValidator),
    inserts: v.array(insertRefValidator),
    schedules: v.array(v.object({ mutationId: v.string(), ordinal: v.number() })),
    uploads: v.array(v.object({ mutationId: v.string(), ordinal: v.number() })),
    crdt: v.array(crdtEffectReferenceValidator),
    revisionCheckpoints: v.array(revisionCheckpointReferenceValidator),
    expiresAt: v.number(),
    consumedAt: v.optional(v.number()),
  })
    .index("by_tokenhash", ["tokenHash"])
    .index("by_clientid_and_requestid_and_functionname", ["clientId", "requestId", "functionName"])
    .index("by_expiresat", ["expiresAt"]),

  crdtFields: defineTable({
    key: v.optional(v.string()),
    table: v.string(),
    rowId: v.string(),
    field: v.string(),
    kind: crdtKindValidator,
    epoch: v.number(),
    detached: v.boolean(),
    createdAt: v.number(),
    // Updated only for explicit detach/remove lifecycle transitions, never for an effect append.
    updatedAt: v.number(),
  })
    .index("by_key", ["key"])
    .index("by_table_and_key", ["table", "key"])
    .index("by_table_and_rowid_and_field", ["table", "rowId", "field"])
    .index("by_detached_and_updatedat", ["detached", "updatedAt"]),

  crdtPayloads: defineTable({
    replayId: v.optional(v.string()),
    state: v.union(v.literal("staged"), v.literal("applied")),
    fieldId: v.optional(v.id("crdtFields")),
    epoch: v.optional(v.number()),
    effectId: v.string(),
    table: v.string(),
    rowId: v.string(),
    field: v.string(),
    kind: crdtKindValidator,
    peerId: v.string(),
    intent: crdtEffectValidator.fields.intent,
    appendCursor: v.optional(v.string()),
    bytes: v.bytes(),
    hash: v.string(),
    createdAt: v.number(),
  })
    .index("by_fieldid_and_epoch_and_effectid", ["fieldId", "epoch", "effectId"])
    .index("by_fieldid_and_epoch_and_appendcursor", ["fieldId", "epoch", "appendCursor"])
    .index("by_fieldid_and_epoch", ["fieldId", "epoch"])
    .index("by_replayid_and_effectid", ["replayId", "effectId"]),

  crdtCheckpoints: defineTable({
    fieldId: v.id("crdtFields"),
    epoch: v.number(),
    sourceCheckpointId: v.optional(v.id("crdtCheckpoints")),
    // This is an immutable causal boundary, not a mutable field head.
    throughCursor: v.optional(v.string()),
    state: v.union(v.literal("requested"), v.literal("ready"), v.literal("failed")),
    blobId: v.optional(v.id("blobs")),
    failure: v.optional(v.string()),
    createdAt: v.number(),
    updatedAt: v.number(),
  })
    .index("by_fieldid_and_epoch_and_throughcursor", ["fieldId", "epoch", "throughCursor"])
    .index("by_field_epoch_state_cursor", ["fieldId", "epoch", "state", "throughCursor"])
    .index("by_blobid", ["blobId"]),

  blobs: defineTable({
    hash: v.string(),
    bytes: v.number(),
    chunks: v.number(),
    state: v.union(v.literal("staging"), v.literal("ready")),
    createdAt: v.number(),
    updatedAt: v.number(),
  })
    .index("by_hash", ["hash"])
    .index("by_updatedat", ["updatedAt"]),

  blobChunks: defineTable({
    blobId: v.id("blobs"),
    ordinal: v.number(),
    bytes: v.bytes(),
    hash: v.string(),
  }).index("by_blobid_and_ordinal", ["blobId", "ordinal"]),

  revisions: defineTable({
    key: v.optional(v.string()),
    revId: v.string(),
    groupId: v.string(),
    table: v.string(),
    rowId: v.string(),
    origin: v.union(
      v.literal("savepoint"),
      v.literal("conflict"),
      v.literal("rejected"),
      v.literal("displaced"),
      v.literal("delete"),
    ),
    status: v.union(v.literal("active"), v.literal("retained")),
    parentRevId: v.optional(v.string()),
    value: v.optional(v.any()),
    deleted: v.boolean(),
    fingerprint: v.optional(v.string()),
    createdAt: v.number(),
  })
    .index("by_revid", ["revId"])
    .index("by_table_and_rowid_and_key", ["table", "rowId", "key"])
    .index("by_table_and_rowid_and_fingerprint", ["table", "rowId", "fingerprint"])
    .index("by_table_and_rowid_and_status", ["table", "rowId", "status"])
    .index("by_table_and_rowid_and_status_and_key", ["table", "rowId", "status", "key"])
    // rev.list: each optional retention selector remains in the database range.
    .index("by_createdat", ["createdAt"])
    .index("by_table_and_createdat", ["table", "createdAt"])
    .index("by_status_and_createdat", ["status", "createdAt"])
    .index("by_origin_and_createdat", ["origin", "createdAt"])
    .index("by_table_and_status_and_createdat", ["table", "status", "createdAt"])
    .index("by_table_and_origin_and_createdat", ["table", "origin", "createdAt"])
    .index("by_status_and_origin_and_createdat", ["status", "origin", "createdAt"])
    .index("by_table_and_status_and_origin_and_createdat", [
      "table",
      "status",
      "origin",
      "createdAt",
    ])
    .index("by_table_and_rowid_and_createdat", ["table", "rowId", "createdAt"])
    .index("by_table_and_rowid_and_status_and_createdat", ["table", "rowId", "status", "createdAt"])
    .index("by_table_and_rowid_and_origin_and_createdat", ["table", "rowId", "origin", "createdAt"])
    .index("by_table_rowid_status_origin_createdat", [
      "table",
      "rowId",
      "status",
      "origin",
      "createdAt",
    ]),

  revisionCrdt: defineTable({
    revId: v.string(),
    field: v.string(),
    kind: crdtKindValidator,
    checkpointId: v.optional(v.id("crdtCheckpoints")),
    blobId: v.optional(v.id("blobs")),
  })
    .index("by_revid", ["revId"])
    .index("by_checkpointid", ["checkpointId"])
    .index("by_blobid", ["blobId"]),

  revisionStaging: defineTable({
    captureId: v.string(),
    table: v.string(),
    rowId: v.string(),
    field: v.string(),
    kind: crdtKindValidator,
    blobId: v.id("blobs"),
    createdAt: v.number(),
  })
    .index("by_captureid", ["captureId"])
    .index("by_blobid", ["blobId"]),

  files: defineTable({
    storageId: v.string(),
    references: v.number(),
    version: v.number(),
    updatedAt: v.number(),
  }).index("by_storageid", ["storageId"]),

  clients: defineTable(
    v.object({ ...clientFields, contractId: v.literal(CURRENT_WIRE_CONTRACT_ID) }),
  )
    .index("by_clientid", ["clientId"])
    .index("by_lastseenat", ["lastSeenAt"])
    .index("by_identity_and_lastseenat", ["identity", "lastSeenAt"]),
});
