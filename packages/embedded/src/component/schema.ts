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

export const storedRuntimeValidator = v.object({
  schemaHash: v.string(),
  moduleGraphHash: v.string(),
  contractId: v.string(),
});
export default defineSchema({
  mutations: defineTable({
    replicaId: v.string(),
    commitSeq: v.int64(),
    mutationId: v.string(),
    replayId: v.string(),
    fingerprint: v.string(),
    logicalFingerprint: v.string(),
    settlement: settlementValidator,
    identity: v.optional(v.string()),
  })
    .index("by_identity_and_mutationid", ["identity", "mutationId"])
    .index("by_identity_and_replayid", ["identity", "replayId"])
    .index("by_identity_and_replica_and_commitseq", ["identity", "replicaId", "commitSeq"]),

  replicas: defineTable({
    identity: v.optional(v.string()),
    replicaId: v.string(),
    seenSeq: v.int64(),
    consumedSeq: v.int64(),
  }).index("by_identity_and_replicaid", ["identity", "replicaId"]),

  replays: defineTable({
    tokenHash: v.string(),
    kind: v.literal("push"),
    replicaId: v.string(),
    commitSeq: v.int64(),
    consumedSeq: v.int64(),
    mutationId: v.string(),
    replayId: v.string(),
    fingerprint: v.string(),
    logicalFingerprint: v.string(),
    runtime: storedRuntimeValidator,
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
    .index("by_expiresat", ["expiresAt"]),

  lineages: defineTable({
    key: v.string(),
    finalKey: v.string(),
    table: v.string(),
    rowId: v.string(),
    field: v.string(),
    epoch: v.number(),
  })
    .index("by_key", ["key"])
    .index("by_finalkey", ["finalKey"]),

  fields: defineTable({
    key: v.optional(v.string()),
    table: v.string(),
    rowId: v.string(),
    field: v.string(),
    kind: crdtKindValidator,
    epoch: v.number(),
    detached: v.boolean(),
    createdAt: v.number(),
    updatedAt: v.number(),
  })
    .index("by_key", ["key"])
    .index("by_table_and_key", ["table", "key"])
    .index("by_table_and_rowid_and_field", ["table", "rowId", "field"])
    .index("by_detached_and_updatedat", ["detached", "updatedAt"]),

  effects: defineTable({
    replayId: v.optional(v.string()),
    state: v.union(v.literal("staged"), v.literal("applied")),
    fieldId: v.optional(v.id("fields")),
    epoch: v.optional(v.number()),
    effectId: v.string(),
    table: v.string(),
    rowId: v.string(),
    field: v.string(),
    kind: crdtKindValidator,
    actorId: v.string(),
    intent: crdtEffectValidator.fields.intent,
    /**
     * The effect's place in the field's log: the commit timestamp of the mutation that applied
     * it. Assigned by the deployment at commit, so two pushes appending to one field never read
     * what the other writes; strictly increasing, so a page read past a cursor misses nothing.
     */
    appendCursor: v.optional(v.commitTs()),
    /**
     * The effect's place among the effects one mutation applied to this field, in the order
     * the replica authored them. Effects of one commit share a cursor; a page never splits them.
     */
    ordinal: v.optional(v.number()),
    bytes: v.bytes(),
    hash: v.string(),
    createdAt: v.number(),
  })
    .index("by_fieldid_and_epoch_and_effectid", ["fieldId", "epoch", "effectId"])
    .index("by_fieldid_and_epoch_and_appendcursor", ["fieldId", "epoch", "appendCursor", "ordinal"])
    .index("by_fieldid_and_epoch", ["fieldId", "epoch"])
    .index("by_replayid_and_effectid", ["replayId", "effectId"]),

  /**
   * The field's causal clock, one row per applied group. A push proves the context it claims by
   * reading the rows its leaves name — each a group this field applied, at the height the leaf
   * says — and writes one row for the group it appends. Rows are written once and never
   * changed, so pushes to one field read and write disjoint rows and never conflict.
   */
  groups: defineTable({
    fieldId: v.id("fields"),
    epoch: v.number(),
    groupId: v.string(),
    effectId: v.string(),
    height: v.int64(),
  }).index("by_fieldid_and_epoch_and_groupid", ["fieldId", "epoch", "groupId"]),

  checkpoints: defineTable({
    fieldId: v.id("fields"),
    epoch: v.number(),
    sourceCheckpointId: v.optional(v.id("checkpoints")),
    throughCursor: v.optional(v.int64()),
    state: v.union(v.literal("requested"), v.literal("ready"), v.literal("failed")),
    blobId: v.optional(v.id("blobs")),
    /** The blob's size and digest, carried here so a pull reads the checkpoint row alone. */
    bytes: v.optional(v.number()),
    hash: v.optional(v.string()),
    /**
     * The causal clock the fold held over this checkpoint's frames, so a verify or read restores
     * it instead of re-deriving every intermediate root. Deployment-private and derivable: a
     * checkpoint without one imports by replay.
     */
    clock: v.optional(v.bytes()),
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

  chunks: defineTable({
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

  snapshots: defineTable({
    revId: v.string(),
    field: v.string(),
    kind: crdtKindValidator,
    checkpointId: v.optional(v.id("checkpoints")),
    blobId: v.optional(v.id("blobs")),
  })
    .index("by_revid", ["revId"])
    .index("by_checkpointid", ["checkpointId"])
    .index("by_blobid", ["blobId"]),

  captures: defineTable({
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
});
