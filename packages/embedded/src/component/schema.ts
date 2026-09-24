import { defineSchema, defineTable } from "convex/server";
import { v } from "convex/values";

import { revisionOriginValidator, revisionStatusValidator } from "../contract/revision";
import {
  mergeEffectValidator,
  mergeKindValidator,
  retentionReasonValidator,
  settlementValidator,
} from "./model";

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

  /** One row per request a push arrived on, so a retry carrying a different mutation is refused. */
  replays: defineTable({
    tokenHash: v.string(),
    fingerprint: v.string(),
    replicaId: v.string(),
    mutationId: v.string(),
    expiresAt: v.number(),
  })
    .index("by_tokenhash", ["tokenHash"])
    .index("by_expiresat", ["expiresAt"]),

  /**
   * The provenance of a row a replica inserted: who inserted it, under which mutation and
   * ordinal. Every merge field of the row is canonical under the provisional key it derives,
   * whenever the field is first written.
   */
  insertions: defineTable({
    table: v.string(),
    rowId: v.string(),
    identityKey: v.string(),
    mutationId: v.string(),
    ordinal: v.number(),
  }).index("by_table_and_rowid", ["table", "rowId"]),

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
    table: v.string(),
    rowId: v.string(),
    field: v.string(),
    kind: mergeKindValidator,
    paged: v.optional(v.literal(true)),
    epoch: v.number(),
    detached: v.boolean(),
    createdAt: v.number(),
    updatedAt: v.number(),
    /**
     * The epoch whose every placed group is recorded in `slots`, so a map or cell requirement is
     * judged from those rows; absent, or another epoch, and requirements fold.
     */
    slotsEpoch: v.optional(v.number()),
  }).index("by_table_and_rowid_and_field", ["table", "rowId", "field"]),

  /**
   * What a map key or cell holds for requirement judgment: its highest-priority assignment, and for
   * a container the map key that published it. `unanswerable` once a retraction or a nested
   * container reaches it, after which its requirements fold.
   */
  slots: defineTable({
    fieldId: v.id("fields"),
    epoch: v.number(),
    container: v.string(),
    key: v.string(),
    unanswerable: v.boolean(),
    best: v.optional(
      v.object({
        operationId: v.string(),
        height: v.int64(),
        actorId: v.string(),
        counter: v.int64(),
        ordinal: v.int64(),
        container: v.optional(v.string()),
        bytes: v.optional(v.number()),
      }),
    ),
    count: v.optional(v.int64()),
    owner: v.optional(
      v.union(
        v.object({
          container: v.string(),
          key: v.string(),
          kind: v.union(
            v.literal("cell"),
            v.literal("count"),
            v.literal("set"),
            v.literal("map"),
            v.literal("sequence"),
            v.literal("text"),
            v.literal("tree"),
          ),
        }),
        v.literal("elsewhere"),
      ),
    ),
  }).index("by_fieldid_and_epoch_and_container_and_key", ["fieldId", "epoch", "container", "key"]),

  effects: defineTable({
    fieldId: v.id("fields"),
    epoch: v.number(),
    effectId: v.string(),
    table: v.string(),
    rowId: v.string(),
    field: v.string(),
    kind: mergeKindValidator,
    actorId: v.string(),
    intent: mergeEffectValidator.fields.intent,
    /**
     * The effect's place in the field's log: the commit timestamp of the mutation that applied
     * it. Assigned by the deployment at commit, so two pushes appending to one field never read
     * what the other writes; strictly increasing, so a page read past a cursor misses nothing.
     */
    appendCursor: v.commitTs(),
    /** The effect's place among the effects one mutation applied to this field; a page never splits them. */
    ordinal: v.number(),
    bytes: v.bytes(),
    hash: v.string(),
    createdAt: v.number(),
  })
    .index("by_fieldid_and_epoch_and_effectid", ["fieldId", "epoch", "effectId"])
    .index("by_fieldid_and_epoch_and_appendcursor", ["fieldId", "epoch", "appendCursor", "ordinal"])
    .index("by_actorid", ["actorId"]),

  /** The field's causal clock, one row per applied group, written once and never changed. */
  groups: defineTable({
    fieldId: v.id("fields"),
    epoch: v.number(),
    groupId: v.string(),
    effectId: v.string(),
    height: v.int64(),
    /** Its effect's place in the log; absent for a group a restore placed before every effect. */
    appendCursor: v.optional(v.commitTs()),
    /**
     * What admission reads of each operation — type and the structure it names, never a value —
     * so judging a group that names this one reads this row rather than its effect's payload.
     */
    operations: v.optional(
      v.array(
        v.object({
          type: v.string(),
          containerId: v.optional(v.string()),
          kind: v.optional(v.string()),
          parentNodeId: v.optional(v.union(v.string(), v.null())),
          scalars: v.optional(v.number()),
          depth: v.optional(v.number()),
        }),
      ),
    ),
    /** The hex SHA-256 of the group's frame, so a replay compares bytes without reading them. */
    digest: v.optional(v.string()),
    /**
     * The root of the causal context the group was authored against: its cut is the `contexts`
     * row of that root. A row without one is judged on the folded field.
     */
    root: v.optional(v.string()),
  })
    .index("by_fieldid_and_epoch_and_groupid", ["fieldId", "epoch", "groupId"])
    .index("by_fieldid_and_epoch_and_appendcursor", ["fieldId", "epoch", "appendCursor"]),

  /**
   * Each distinct causal context a placed group was authored against, by the root it digests to:
   * the cut the closure law joins when a later context names that group as a head. Groups authored
   * on one clock share one row.
   */
  contexts: defineTable({
    fieldId: v.id("fields"),
    epoch: v.number(),
    root: v.string(),
    /** The context's leaves as the wire spells them. */
    leaves: v.bytes(),
  }).index("by_fieldid_and_epoch_and_root", ["fieldId", "epoch", "root"]),

  checkpoints: defineTable({
    fieldId: v.id("fields"),
    epoch: v.number(),
    /** Absent on the checkpoint a restore opens an epoch with: it stands before every effect. */
    throughCursor: v.optional(v.int64()),
    blobId: v.id("blobs"),
    /** The blob's size and digest, carried here so a pull reads the checkpoint row alone. */
    bytes: v.number(),
    hash: v.string(),
    /** The clock the fold held over these frames, restored instead of re-deriving every root. */
    clock: v.bytes(),
    createdAt: v.number(),
    updatedAt: v.number(),
  })
    .index("by_fieldid_and_epoch_and_throughcursor", ["fieldId", "epoch", "throughCursor"])
    .index("by_blobid", ["blobId"]),

  /**
   * A retention hold: something in flight — a restore, an export, a reader paging a checkpoint —
   * that still needs one field epoch's history, or one checkpoint of it. Collection never deletes
   * what an unexpired hold names; a hold lapses at `expiresAt`, so an abandoned one pins nothing.
   */
  holds: defineTable({
    fieldId: v.id("fields"),
    epoch: v.number(),
    reason: retentionReasonValidator,
    checkpointId: v.optional(v.id("checkpoints")),
    expiresAt: v.number(),
  })
    .index("by_fieldid_and_epoch", ["fieldId", "epoch"])
    .index("by_checkpointid", ["checkpointId"]),

  /** One field's collection pass in flight, so a second schedule starts no second pass. */
  passes: defineTable({ fieldId: v.id("fields"), limit: v.number() }).index("by_fieldid", [
    "fieldId",
  ]),

  /**
   * The shadow C2 arena published beside each checkpoint: derived from the history it names and
   * never read to serve. A root that disagreed with that history holds the finding instead.
   */
  arenaRoots: defineTable({
    fieldId: v.id("fields"),
    epoch: v.number(),
    checkpointId: v.id("checkpoints"),
    /** The build its pages belong to; absent on a finding, whose field rebuilds on its next fold. */
    build: v.optional(v.string()),
    groups: v.optional(v.string()),
    /** The cell and map values index; absent once a group carries what it does not keep yet. */
    values: v.optional(v.string()),
    causal: v.optional(v.string()),
    count: v.number(),
    finding: v.optional(v.string()),
  })
    .index("by_checkpointid", ["checkpointId"])
    .index("by_fieldid", ["fieldId"]),

  /** An arena's content-addressed pages, per field and build, so dead builds are collected whole. */
  arenaPages: defineTable({
    fieldId: v.id("fields"),
    build: v.string(),
    digest: v.string(),
    bytes: v.bytes(),
  }).index("by_fieldid_and_build_and_digest", ["fieldId", "build", "digest"]),

  blobs: defineTable({
    hash: v.string(),
    bytes: v.number(),
    chunks: v.number(),
    /**
     * The SHA-256 state over every chunk before the last, from which an append resumes `hash`.
     * Derived, so a blob stored without it has it rebuilt by the first fold that extends it.
     */
    state: v.optional(v.bytes()),
    createdAt: v.number(),
    updatedAt: v.number(),
  }).index("by_hash", ["hash"]),

  chunks: defineTable({
    blobId: v.id("blobs"),
    ordinal: v.number(),
    bytes: v.bytes(),
    hash: v.string(),
  }).index("by_blobid_and_ordinal", ["blobId", "ordinal"]),

  revisions: defineTable({
    revId: v.string(),
    groupId: v.string(),
    table: v.string(),
    rowId: v.string(),
    origin: revisionOriginValidator,
    status: revisionStatusValidator,
    parentRevId: v.optional(v.string()),
    value: v.optional(v.any()),
    deleted: v.boolean(),
    fingerprint: v.string(),
    createdAt: v.number(),
  })
    .index("by_revid", ["revId"])
    .index("by_table_and_rowid_and_fingerprint", ["table", "rowId", "fingerprint"])
    .index("by_table_and_rowid_and_status", ["table", "rowId", "status"])
    .index("by_table_and_rowid_and_createdat", ["table", "rowId", "createdAt"]),

  snapshots: defineTable({
    revId: v.string(),
    field: v.string(),
    kind: mergeKindValidator,
    blobId: v.id("blobs"),
    /** The field epoch the snapshot's groups were admitted at; restoring it proves against them. */
    fieldId: v.optional(v.id("fields")),
    epoch: v.optional(v.number()),
  })
    .index("by_revid", ["revId"])
    .index("by_blobid", ["blobId"])
    .index("by_fieldid_and_epoch", ["fieldId", "epoch"]),
});
