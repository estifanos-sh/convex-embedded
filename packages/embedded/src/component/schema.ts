import { defineSchema, defineTable } from "convex/server";
import { v } from "convex/values";

import { pageValidator, shapeValidator } from "./pages";
import { revisionOriginValidator, revisionStatusValidator } from "../contract/revision";
import {
  arenaValidator,
  mergeEffectValidator,
  mergeKindValidator,
  retentionReasonValidator,
  settlementValidator,
} from "./model";

export default defineSchema({
  /**
   * One run of a replicated query a replica holds: a `paginate` window pinned by `cursor` and
   * `endCursor` (open-ended once `null`), or a whole unpaginated query. `lo`, `hi` and `edge` are
   * its paginated read's coverage and the boundary its successor starts from.
   */
  pages: defineTable(pageValidator.fields)
    .index("by_replicaid_and_identity_and_epoch_and_dirty", [
      "replicaId",
      "identity",
      "epoch",
      "dirty",
    ])
    .index("by_epoch", ["epoch"]),

  /**
   * One topic a clean page's reads depend on, and the keys `lo < key <= hi` it covered there.
   * Among one replica's holders with one `lo`, the widest sorts last, so a descending read of the
   * index meets it first.
   */
  holders: defineTable({
    topic: v.bytes(),
    /** The table the topic reads, which `rows.touch` finds it by. */
    table: v.string(),
    replicaId: v.string(),
    lo: v.bytes(),
    hi: v.bytes(),
    pageId: v.id("pages"),
  })
    .index("by_topic_and_replicaid_and_lo_and_hi", ["topic", "replicaId", "lo", "hi"])
    .index("by_pageid", ["pageId"])
    .index("by_table", ["table"]),

  /**
   * The row-sync epoch, one document once `rows.rotate` first runs (epoch 0 before): every page
   * belongs to one, and a replica at another is answered `EMBEDDED_REBASE`.
   */
  epochs: defineTable({ epoch: v.number() }),

  /** Each index range shape some page reads; inserted once, never updated. */
  shapes: defineTable(shapeValidator.fields).index("by_table_and_index_and_length", [
    "table",
    "index",
    "length",
  ]),

  mutations: defineTable({
    replicaId: v.string(),
    commitSeq: v.int64(),
    mutationId: v.string(),
    replayId: v.string(),
    fingerprint: v.string(),
    logicalFingerprint: v.string(),
    settlement: settlementValidator,
    identity: v.string().optional(),
  })
    .index("by_identity_and_mutationid", ["identity", "mutationId"])
    .index("by_identity_and_replayid", ["identity", "replayId"])
    .index("by_identity_and_replica_and_commitseq", ["identity", "replicaId", "commitSeq"]),

  replicas: defineTable({
    identity: v.string().optional(),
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
   * Each sweep in flight, so nothing starts a second chain of passes beside it: the replay sweep
   * the cron starts, and the orphan sweep a finished collection pass starts, at the cursor its
   * next slice resumes from.
   */
  sweeps: defineTable({
    name: v.union(v.literal("replays"), v.literal("orphans")),
    cursor: v.optional(v.union(v.string(), v.null())),
  }).index("by_name", ["name"]),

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
    /** The id the replica minted for the row: its lineage id inside collaborative values. */
    lineage: v.optional(v.string()),
  })
    .index("by_table_and_rowid", ["table", "rowId"])
    .index("by_table_and_lineage", ["table", "lineage"]),

  /**
   * The rows one replica minted ids for, a page of counters at a time: the ids it mints are its
   * table, one random prefix and a counter, and a page holds the hosted row of each of 32
   * consecutive counters, so a value naming a thousand of them reads a page per 32, not a row each.
   */
  mints: defineTable({
    table: v.string(),
    prefix: v.string(),
    page: v.number(),
    rows: v.array(v.object({ counter: v.number(), rowId: v.string() })),
  }).index("by_table_and_prefix_and_page", ["table", "prefix", "page"]),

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
    epoch: v.number(),
    detached: v.boolean(),
    createdAt: v.number(),
    updatedAt: v.number(),
    /**
     * The epoch whose every placed group is recorded in `slots`, so its projection is bounded from
     * those rows; absent, or another epoch, and every append measures the projection exactly.
     */
    slotsEpoch: v.number().optional(),
  }).index("by_table_and_rowid_and_field", ["table", "rowId", "field"]),

  /**
   * The bounds a field's projection is held under: for a map key or cell the priority and JSON
   * bytes of its highest-priority assignment, and for a bound row (`count`) the keys, items or
   * bytes it bounds from above.
   */
  slots: defineTable({
    fieldId: v.id("fields"),
    epoch: v.number(),
    container: v.string(),
    key: v.string(),
    best: v
      .object({
        height: v.int64(),
        actorId: v.string(),
        counter: v.int64(),
        ordinal: v.int64(),
        bytes: v.number(),
      })
      .optional(),
    count: v.int64().optional(),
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
    appendCursor: v.commitTs().optional(),
    /**
     * What admission reads of each operation — type and the structure it names, never a value —
     * so judging a group that names this one reads this row rather than its effect's payload.
     */
    operations: v
      .array(
        v.object({
          type: v.string(),
          containerId: v.string().optional(),
          kind: v.string().optional(),
          parentNodeId: v.union(v.string(), v.null()).optional(),
          scalars: v.number().optional(),
          depth: v.number().optional(),
        }),
      )
      .optional(),
    /**
     * The hex SHA-256 of the group's identity (its frame without the witness), so a replay
     * compares groups without reading them.
     */
    digest: v.string().optional(),
    /**
     * The root of the causal context the group was authored against: its cut is the `contexts`
     * row of that root. A row without one is judged on the folded field.
     */
    root: v.string().optional(),
  })
    .index("by_fieldid_and_epoch_and_groupid", ["fieldId", "epoch", "groupId"])
    .index("by_fieldid_and_epoch_and_appendcursor", ["fieldId", "epoch", "appendCursor"]),

  /**
   * Each distinct causal context a placed group was authored against, by the root it digests to:
   * what a witness naming that group rebuilds from, and what the closure law checks a change
   * against. Groups authored on one clock share one row. The row holds the summary of the
   * context's trie, whose branches are `clockNodes`, so a context is read as far as it is walked.
   */
  contexts: defineTable({
    fieldId: v.id("fields"),
    epoch: v.number(),
    root: v.string(),
    /** The summary of the trie's root node; empty for the empty context. */
    trie: v.bytes(),
  }).index("by_fieldid_and_epoch_and_root", ["fieldId", "epoch", "root"]),

  /**
   * One branch of a field epoch's context tries, filed under its hash: its bit and its children's
   * summaries. Content addressed, so contexts that share a subtree share its rows, and a context
   * one change past another adds only the branches on that change's path.
   */
  clockNodes: defineTable({
    fieldId: v.id("fields"),
    epoch: v.number(),
    key: v.string(),
    body: v.bytes(),
  }).index("by_fieldid_and_epoch_and_key", ["fieldId", "epoch", "key"]),

  checkpoints: defineTable({
    fieldId: v.id("fields"),
    epoch: v.number(),
    /** Absent on the checkpoint a restore opens an epoch with: it stands before every effect. */
    throughCursor: v.int64().optional(),
    blobId: v.id("blobs"),
    /** The blob's size and digest, carried here so a pull reads the checkpoint row alone. */
    bytes: v.number(),
    hash: v.string(),
    /** The clock the fold held over these frames, restored instead of re-deriving every root. */
    clock: v.bytes(),
    /**
     * The arena derived from these frames: its build and the digest of each tree's directory, or
     * the finding that dropped it. Absent while a rebuild is in flight.
     */
    arena: arenaValidator.optional(),
    /**
     * The newest state image of the field at or before this checkpoint, carried forward by every
     * fold until a newer one is written: what a replica pulling the field installs instead of its
     * history. `through` is the image's cut in the log, and `logBytes` the checkpoint's size when
     * it was written, which decides when the next is due.
     */
    imageBlobId: v.id("blobs").optional(),
    image: v
      .object({
        bytes: v.number(),
        hash: v.string(),
        through: v.int64().optional(),
        logBytes: v.number(),
      })
      .optional(),
    /**
     * The arena a restore folded from its snapshot, filed whole as pages in one blob, until a build
     * has copied them into its own: the roots they publish, the blob's size, and how many of the
     * checkpoint's bytes they cover, past which the build folds what folds appended since.
     */
    restoredBlobId: v.id("blobs").optional(),
    restored: v
      .object({
        bytes: v.number(),
        frames: v.number(),
        groups: v.string(),
        values: v.string(),
        causal: v.string(),
        count: v.number(),
      })
      .optional(),
    createdAt: v.number(),
    updatedAt: v.number(),
  })
    .index("by_fieldid_and_epoch_and_throughcursor", ["fieldId", "epoch", "throughCursor"])
    .index("by_blobid", ["blobId"])
    .index("by_imageblobid", ["imageBlobId"])
    .index("by_restoredblobid", ["restoredBlobId"]),

  /**
   * A retention hold: something in flight — a restore, an export, a reader paging a checkpoint —
   * that still needs one field epoch's history, or one checkpoint of it. Collection never deletes
   * what an unexpired hold names; a hold lapses at `expiresAt`, so an abandoned one pins nothing.
   */
  holds: defineTable({
    fieldId: v.id("fields"),
    epoch: v.number(),
    reason: retentionReasonValidator,
    checkpointId: v.id("checkpoints").optional(),
    expiresAt: v.number(),
  })
    .index("by_fieldid_and_epoch_and_expiresat", ["fieldId", "epoch", "expiresAt"])
    .index("by_checkpointid", ["checkpointId"]),

  /**
   * An epoch its field left whose rows collection may still take: entered when a restore closes
   * it or a snapshot that kept its groups goes, and left once nothing more of it is collectable.
   */
  retired: defineTable({ fieldId: v.id("fields"), epoch: v.number() }).index(
    "by_fieldid_and_epoch",
    ["fieldId", "epoch"],
  ),

  /** One field's collection pass in flight, so a second schedule starts no second pass. */
  passes: defineTable({ fieldId: v.id("fields"), limit: v.number() }).index("by_fieldid", [
    "fieldId",
  ]),
  /**
   * The C2 arena's pages, per field and build: each tree's leaves keyed by position, and under
   * `root` its directories and causal page. Rewritten in place by the fold, so a dead build is
   * collected whole.
   */
  arenaPages: defineTable({
    fieldId: v.id("fields"),
    build: v.string(),
    tree: v.union(v.literal("groups"), v.literal("values"), v.literal("order"), v.literal("root")),
    position: v.string(),
    bytes: v.bytes(),
  }).index("by_fieldid_and_build_and_tree_and_position", ["fieldId", "build", "tree", "position"]),

  /**
   * One field's arena rebuild in flight: its epoch, how far into the checkpoint's bytes it has
   * folded, and the roots of what it has built so far. Its id names the build.
   */
  builds: defineTable({
    fieldId: v.id("fields"),
    epoch: v.number(),
    offset: v.number(),
    groups: v.string().optional(),
    values: v.string().optional(),
    count: v.number(),
  }).index("by_fieldid", ["fieldId"]),

  blobs: defineTable({
    hash: v.string(),
    bytes: v.number(),
    chunks: v.number(),
    /**
     * The SHA-256 state over every chunk before the last, from which an append resumes `hash`.
     * Derived, so a blob stored without it has it rebuilt by the first fold that extends it.
     */
    state: v.bytes().optional(),
    /**
     * The blob holding this one's first `shared` chunks, whole and at the same ordinals: a fold
     * extending a blob another holder keeps writes only the chunks it changes. `base` holds at
     * least chunk `shared - 1` itself, so a read walks at most one base per chunk.
     */
    base: v.id("blobs").optional(),
    shared: v.number().optional(),
    createdAt: v.number(),
    updatedAt: v.number(),
  })
    .index("by_hash", ["hash"])
    .index("by_base", ["base"]),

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
    parentRevId: v.string().optional(),
    value: v.any().optional(),
    deleted: v.boolean(),
    fingerprint: v.string(),
    createdAt: v.number(),
  })
    .index("by_revid", ["revId"])
    .index("by_table_and_rowid_and_fingerprint", ["table", "rowId", "fingerprint"])
    .index("by_table_and_rowid_and_status", ["table", "rowId", "status"])
    .index("by_table_and_rowid_and_createdat_and_revid", ["table", "rowId", "createdAt", "revId"]),

  snapshots: defineTable({
    revId: v.string(),
    field: v.string(),
    kind: mergeKindValidator,
    blobId: v.id("blobs"),
    /** The field epoch the snapshot's groups were admitted at; restoring it proves against them. */
    fieldId: v.id("fields").optional(),
    epoch: v.number().optional(),
  })
    .index("by_revid", ["revId"])
    .index("by_blobid", ["blobId"])
    .index("by_fieldid_and_epoch", ["fieldId", "epoch"]),
});
