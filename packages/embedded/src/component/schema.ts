import { defineSchema, defineTable } from "convex/server";
import { v } from "convex/values";

import { workValidator } from "./pass";
import { receiptValidator } from "./sequenced/answers";
import { shapeValidator, storedPageValidator } from "./pages";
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
   * The sequenced protocol's fields (protocol §4.2, `sequenced/`). A field's head row holds its
   * kind, its seq, the writers of its newest entries and its sequencer's state: for a text, its
   * visible tree's top page, whose other pages (`treePages`, keyed by their digest) and immutable
   * text copy are documents of their own; for every other kind, the bases of its whole state
   * (`states`). Its log and each writer's admission cursor and receipts are documents of their
   * own. Only the sequencer writes a head row, so pushes never conflict.
   */
  heads: defineTable({
    field: v.string(),
    /** The field's declared kind (`sequence/schema.ts` `Kind`); a text when absent. */
    kind: v.optional(v.any()),
    seq: v.number(),
    top: v.optional(v.object({ id: v.bytes(), level: v.number() })),
    /** The top page itself: every edit rewrites it, so it is held here, not as a document. */
    head: v.optional(v.bytes()),
    count: v.number(),
    /** The visible length at seq 0, which a seed sets. */
    initial: v.number(),
    /** The writer of the newest entry, and the newest seq any other writer's entry holds. */
    last: v.optional(v.object({ writer: v.string(), seq: v.number() })),
    prior: v.number(),
    /** Pages the tree reaches, page documents written, and writes a stored page answered. */
    pages: v.number(),
    written: v.number(),
    reused: v.number(),
    /** Page documents stored, live or garbage, and log rows collected. */
    stored: v.number(),
    dropped: v.number(),
    /** Open snapshot holds, and the lowest seq any of them pins. */
    holds: v.number(),
    pinned: v.optional(v.number()),
    /** The log is kept from the floor: the oldest base the copy keeps, and below no held seq. */
    floor: v.number(),
    /** The deployment writer's next clock in this field, which Head outcomes mint from. */
    clock: v.number(),
    /**
     * The sequencer's copy of the text: batches sequenced, span bytes since the newest base, and
     * the bases kept, oldest first (`spans`, `bases`).
     */
    spans: v.optional(
      v.object({
        batches: v.number(),
        weight: v.number(),
        bases: v.array(v.object({ seq: v.number(), batch: v.number() })),
      }),
    ),
    /**
     * A kind other than text: entry bytes logged since the newest base, the bases kept, oldest
     * first, each with its size (`states`), and the newest seq whose entry holds a fixup, past which
     * a record's `B` is never the head as it stands.
     */
    state: v.optional(
      v.object({
        weight: v.number(),
        bases: v.array(v.object({ seq: v.number(), bytes: v.number() })),
        fixed: v.number(),
      }),
    ),
  }).index("by_field", ["field"]),
  /** A field's whole state at `seq`, in parts: a base canonical(S) stands on for a kind other than text. */
  states: defineTable({
    field: v.string(),
    seq: v.number(),
    part: v.number(),
    data: v.bytes(),
  }).index("by_field_and_seq_and_part", ["field", "seq", "part"]),
  /**
   * A record a push compiled and the sequencer has yet to place, or has placed: immutable, so a
   * later push of its replica reads it without conflicting with anything (the sequencer spike).
   */
  records: defineTable({
    field: v.string(),
    writer: v.bytes(),
    hex: v.string(),
    counter: v.number(),
    base: v.number(),
    /** The first clock the field's edits mint: the record's own, or past its earlier fields'. */
    clock: v.number(),
    merged: v.boolean(),
    /** The field's edits: the record's when merged, the run's compile otherwise. */
    changes: v.bytes(),
    /** A text's: what the changes' deletes take from `B`. */
    removed: v.string(),
    /** A kind other than text: the repairs its `B` made of its writer's earlier records (§3.3). */
    fixes: v.optional(v.bytes()),
  }).index("by_hex_and_counter_and_field", ["hex", "counter", "field"]),
  /**
   * Whether the sequencer driver is running: one action for every field's chain, one run at a
   * time. Only a wake reads it, never a push, and a wake that finds it running writes nothing.
   */
  sequencers: defineTable({
    running: v.boolean(),
    /** Each driver a wake starts takes the next term; a stop or resume of an older one is void. */
    term: v.number(),
    /** The job driving now, whose state tells a wake whether the driver still runs. */
    job: v.optional(v.id("_scheduled_functions")),
  }),
  /** Records waiting for the sequencer, in arrival order. */
  queue: defineTable({
    field: v.string(),
    record: v.id("records"),
    /** The oldest seq its placement reads the log from: the log is kept down to it. */
    needs: v.number(),
  })
    .index("by_field", ["field"])
    .index("by_field_and_needs", ["field", "needs"])
    .index("by_record", ["record"]),
  /**
   * The text copy as immutable documents keyed by unit: a level-0 unit is a sequencer batch's
   * composed change, a level-L unit the composition of 16 consecutive level L−1 units. A unit's
   * document holds the changes of its block's units from the block's start through its own
   * (`deltas`), so a reader takes any run of them from one document; `from` and `to` are the seqs
   * before and after the unit, `start` the seq before its block's first unit.
   */
  spans: defineTable({
    field: v.string(),
    level: v.number(),
    index: v.number(),
    from: v.number(),
    to: v.number(),
    start: v.number(),
    deltas: v.array(v.bytes()),
  })
    .index("by_field_and_level_and_index", ["field", "level", "index"])
    .index("by_field_and_level_and_to", ["field", "level", "to"]),
  /** The whole text after `batch` batches (at `seq`), in parts. */
  bases: defineTable({
    field: v.string(),
    seq: v.number(),
    batch: v.number(),
    part: v.number(),
    text: v.string(),
  }).index("by_field_and_seq_and_part", ["field", "seq", "part"]),
  /** Pages superseded while a snapshot held the tree, collected once no hold remains. */
  garbage: defineTable({
    field: v.string(),
    id: v.bytes(),
    page: v.id("treePages"),
  })
    .index("by_field", ["field"])
    .index("by_field_and_id", ["field", "id"]),
  /** A snapshot's pinned tree, read a page range at a time until the device closes it. */
  snapshots: defineTable({
    field: v.string(),
    seq: v.number(),
    top: v.optional(v.object({ id: v.bytes(), level: v.number() })),
    head: v.optional(v.bytes()),
    count: v.number(),
  }),
  treePages: defineTable({
    field: v.string(),
    id: v.bytes(),
    data: v.bytes(),
  }).index("by_field_and_id", ["field", "id"]),
  /**
   * The log as immutable pages, one a sequencer batch: the entries it placed, seqs `first` through
   * `last`. The page holding seq s is the first with `last ≥ s`, so a reader's range ends at a page
   * that exists, and an append never lands inside it.
   */
  logPages: defineTable({
    field: v.string(),
    first: v.number(),
    last: v.number(),
    rows: v.array(
      v.object({
        seq: v.number(),
        base: v.number(),
        writer: v.bytes(),
        counter: v.number(),
        changes: v.optional(v.bytes()),
        removed: v.optional(v.string()),
        entry: v.bytes(),
        erased: v.string(),
        length: v.number(),
        /** A merged record of a kind other than text, as its writer's branch replays it. */
        own: v.optional(v.bytes()),
      }),
    ),
  }).index("by_field_and_last", ["field", "last"]),
  /**
   * Each writer's admission (§P6): its cursor, its clock and the receipts above what its device
   * acknowledged. A replica's writer is its device's; a field's hosted writer has one too.
   */
  admissions: defineTable({
    writer: v.string(),
    readyThrough: v.number(),
    /** The least clock the replica's next record may mint from: its ids are never reused. */
    clock: v.number(),
    /** The receipts its device has not acknowledged: the records in flight (§P6). */
    receipts: v.array(receiptValidator),
  }).index("by_writer", ["writer"]),
  /**
   * One run of a replicated query a replica holds: a `paginate` window pinned by `cursor` and
   * `endCursor` (open-ended once `null`), or a whole unpaginated query. `lo`, `hi` and `edge` are
   * its paginated read's coverage and the boundary its successor starts from.
   */
  pages: defineTable(storedPageValidator.fields),

  /**
   * Whether a page must run again, kept apart from the page so the fan marks it without reading
   * its members (`Flags`).
   */
  /** The deployment's secret, which keys its grants of page registrations (`Grants`). */
  keys: defineTable({ secret: v.bytes() }),

  /**
   * Each granted registration group a hold spent, and the pages it wrote, kept apart from the
   * pages so closing one never makes its grant spendable again; collected with its epoch, whose
   * rotation invalidates every grant read under it.
   */
  redemptions: defineTable({
    grant: v.string(),
    epoch: v.number(),
    pages: v.array(v.id("pages")),
  })
    .index("by_grant", ["grant"])
    .index("by_epoch", ["epoch"]),

  flags: defineTable({
    pageId: v.id("pages"),
    identity: v.optional(v.string()),
    replicaId: v.string(),
    epoch: v.number(),
    dirty: v.boolean(),
    /** The page's run its current holders were filed under. */
    generation: v.number(),
    /** A registration toward the next generation, while one is in progress (`Building`). */
    building: v.optional(
      v.object({ generation: v.number(), set: v.string(), through: v.string() }),
    ),
  })
    .index("by_pageid", ["pageId"])
    .index("by_replicaid_and_identity_and_epoch_and_dirty", [
      "replicaId",
      "identity",
      "epoch",
      "dirty",
    ])
    .index("by_epoch", ["epoch"]),

  /**
   * One topic a clean page's reads depend on and the keys `lo < key <= hi` it covered there, in
   * a cluster of the replica's holders on the topic (`Holders`). A read from the topic's beginning
   * (empty `lo`) has none, and a `pending` one has none until the clusters it bridges are merged.
   */
  holders: defineTable({
    topic: v.bytes(),
    /** The table the topic reads, which `rows.touch` finds it by. */
    table: v.string(),
    replicaId: v.string(),
    lo: v.bytes(),
    hi: v.bytes(),
    cluster: v.optional(v.id("clusters")),
    pending: v.optional(v.literal(true)),
    pageId: v.id("pages"),
    /** The page's generation that filed it; an earlier one than its flag's is stale. */
    generation: v.number(),
    /** The digest of its topic, table and range (`Holders.digest`). */
    digest: v.string(),
  })
    .index("by_topic_and_replicaid_and_lo_and_hi", ["topic", "replicaId", "lo", "hi"])
    .index("by_pageid_and_pending", ["pageId", "pending"])
    .index("by_pageid_and_digest", ["pageId", "digest"])
    .index("by_pageid_and_generation", ["pageId", "generation"])
    .index("by_cluster", ["cluster"])
    .index("by_table", ["table"]),

  /**
   * A node of a replica's cluster forest on one topic. A root (`parent` null) spans the union
   * `lo < key <= hi` of every holder beneath it, and the roots on a topic are disjoint; a node
   * merged under another keeps the range it had, which its siblings' do not cross. `count` is its
   * holders and child nodes, and `rank` bounds its height (union by rank).
   */
  clusters: defineTable({
    topic: v.bytes(),
    replicaId: v.string(),
    parent: v.union(v.id("clusters"), v.null()),
    lo: v.bytes(),
    hi: v.bytes(),
    count: v.number(),
    rank: v.number(),
  })
    .index("by_topic_and_replicaid_and_parent_and_lo", ["topic", "replicaId", "parent", "lo"])
    .index("by_count", ["count"]),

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

  /**
   * A replica's upload of one file it stored (`Uploads`): reserved by its local id, digest and
   * size before the deployment hands out an upload URL, and bound to the `_storage` file that URL
   * stored once its digest and size match. A replica holds at most one unbound reservation.
   */
  uploads: defineTable({
    identity: v.string().optional(),
    replicaId: v.string(),
    localStorageId: v.string(),
    sha256: v.string(),
    size: v.number(),
    storageId: v.string().optional(),
  })
    .index("by_identity_and_replicaid_and_localstorageid", [
      "identity",
      "replicaId",
      "localStorageId",
    ])
    .index("by_identity_and_replicaid_and_storageid", ["identity", "replicaId", "storageId"])
    .index("by_storageid", ["storageId"]),

  /**
   * One row per request a push arrived on, so a retry carrying a different mutation is refused,
   * held until the replica reports the mutation it settled consumed.
   */
  replays: defineTable({
    tokenHash: v.string(),
    fingerprint: v.string(),
    replicaId: v.string(),
    mutationId: v.string(),
  })
    .index("by_tokenhash", ["tokenHash"])
    .index("by_replicaid_and_mutationid", ["replicaId", "mutationId"]),

  /**
   * The provenance of a row a replica inserted: who inserted it, under which mutation and
   * ordinal. Every merge field of the row is canonical under the provisional key it derives,
   * whenever the field is first written.
   */
  /**
   * What a hosted read of a replicated row reads of it, kept by the commit that lands each group:
   * the lineage id of a row a replica inserted offline, and each collaborative field's lineage key,
   * the commit of its newest group, and its rendered value. One point read answers a row; the
   * arena is read only for a replay's base and for history.
   */
  copies: defineTable({
    table: v.string(),
    rowId: v.string(),
    lineage: v.optional(v.string()),
    fields: v.array(
      v.object({
        field: v.string(),
        lineage: v.bytes(),
        cursor: v.optional(v.commitTs()),
        value: v.optional(v.any()),
      }),
    ),
  }).index("by_table_and_rowid", ["table", "rowId"]),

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

  /**
   * The owner each id prefix belongs to (`Effects.owner`: an identity key and a replica root):
   * the one whose replay first inserted a row under it. No other may claim an id under it.
   */
  minters: defineTable({
    prefix: v.string(),
    owner: v.string(),
  }).index("by_prefix", ["prefix"]),

  lineages: defineTable({
    key: v.bytes(),
    finalKey: v.bytes(),
    table: v.string(),
    rowId: v.string(),
    field: v.string(),
  })
    .index("by_key", ["key"])
    .index("by_finalkey", ["finalKey"]),

  fields: defineTable({
    table: v.string(),
    rowId: v.string(),
    field: v.string(),
    kind: mergeKindValidator,
    detached: v.boolean(),
    createdAt: v.number(),
    updatedAt: v.number(),
    /** The JSON bytes of every container's tally (`tallies`); absent before its first fold. */
    bytes: v.optional(v.number()),
  }).index("by_table_and_rowid_and_field", ["table", "rowId", "field"]),

  /**
   * The tallies a field's projection is held under (`Tallies`): per container its live keys,
   * items and JSON bytes as its arena last folded them.
   */
  tallies: defineTable({
    fieldId: v.id("fields"),
    /** The container's operation id; empty for the field's root. */
    container: v.bytes(),
    keys: v.number(),
    items: v.number(),
    bytes: v.number(),
  }).index("by_fieldid_and_container", ["fieldId", "container"]),

  effects: defineTable({
    fieldId: v.id("fields"),
    effectId: v.bytes(),
    table: v.string(),
    rowId: v.string(),
    field: v.string(),
    kind: mergeKindValidator,
    actorId: v.bytes(),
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
    hash: v.bytes(),
    createdAt: v.number(),
  })
    .index("by_fieldid_and_effectid", ["fieldId", "effectId"])
    .index("by_fieldid_and_appendcursor", ["fieldId", "appendCursor", "ordinal"]),

  /**
   * The field each actor is bound to: the first its effects landed in. Kept apart from the log,
   * which collection takes below a field's newest image, so a binding outlives its effects.
   * `head` is the cursor of its newest effect, and `owner` the identity and replica root whose
   * replay bound it (none for the deployment's hosted writer): only that owner's pushes author as
   * the actor, and a merge witness judges a field's movement by it.
   */
  actors: defineTable({
    actorId: v.bytes(),
    fieldId: v.id("fields"),
    head: v.commitTs(),
    owner: v.optional(v.string()),
  })
    .index("by_actorid", ["actorId"])
    .index("by_fieldid_and_head", ["fieldId", "head"]),

  /**
   * How far collection has taken a field's log: every effect at or below `through` may be gone,
   * so a causal read from below it is answered `stale` and the replica installs the image.
   */
  floors: defineTable({ fieldId: v.id("fields"), through: v.int64() }).index("by_fieldid", [
    "fieldId",
  ]),

  /** The field's causal clock, one row per applied group, written once and never changed. */
  groups: defineTable({
    fieldId: v.id("fields"),
    groupId: v.bytes(),
    effectId: v.bytes(),
    height: v.int64(),
    /** Its effect's place in the log. */
    appendCursor: v.commitTs(),
    /**
     * What admission reads of each operation — type and the structure it names, never a value —
     * so judging a group that names this one reads this row rather than its effect's payload.
     */
    operations: v
      .array(
        v.object({
          type: v.string(),
          containerId: v.bytes().optional(),
          kind: v.string().optional(),
          parentNodeId: v.union(v.bytes(), v.null()).optional(),
          scalars: v.number().optional(),
          depth: v.number().optional(),
        }),
      )
      .optional(),
    /**
     * The SHA-256 of the group's identity (its frame without the witness), so a replay compares
     * groups without reading them.
     */
    digest: v.bytes().optional(),
    /**
     * The root of the causal context the group was authored against: its cut is the `contexts`
     * row of that root.
     */
    root: v.bytes().optional(),
  })
    .index("by_fieldid_and_groupid", ["fieldId", "groupId"])
    .index("by_fieldid_and_appendcursor", ["fieldId", "appendCursor"]),

  /**
   * Each distinct causal context a placed group was authored against, by the root it digests to:
   * what a witness naming that group rebuilds from, and what the closure law checks a change
   * against. Groups authored on one clock share one row. The row holds the summary of the
   * context's trie, whose branches are `clockNodes`, so a context is read as far as it is walked.
   */
  contexts: defineTable({
    fieldId: v.id("fields"),
    root: v.bytes(),
    /** The summary of the trie's root node; empty for the empty context. */
    trie: v.bytes(),
    /**
     * The log place of the push that first filed it, so a read of the unfolded tail reads the
     * contexts its groups stand on as one range rather than one lookup per group.
     */
    appendCursor: v.optional(v.commitTs()),
  })
    .index("by_fieldid_and_root", ["fieldId", "root"])
    .index("by_fieldid_and_appendcursor", ["fieldId", "appendCursor"]),

  /**
   * One branch of a field's context tries, filed under its hash: its bit and its children's
   * summaries. Content addressed, so contexts that share a subtree share its rows, and a context
   * one change past another adds only the branches on that change's path.
   */
  clockNodes: defineTable({
    fieldId: v.id("fields"),
    key: v.bytes(),
    body: v.bytes(),
  }).index("by_fieldid_and_key", ["fieldId", "key"]),

  checkpoints: defineTable({
    fieldId: v.id("fields"),
    throughCursor: v.optional(v.commitTs()),
    /** The bytes of log applied through this checkpoint, which decide when an image is due. */
    bytes: v.number(),
    /** The clock of the groups applied, restored instead of re-deriving every root. */
    clock: v.bytes(),
    /** The field's arena as of this checkpoint: the digest of each tree's directory. */
    arena: arenaValidator,
    /**
     * The newest state image of the field at or before this checkpoint, carried forward by every
     * push until a newer one is written: what a replica pulling the field installs instead of its
     * history. `through` is the image's cut in the log, and `logBytes` the checkpoint's size when
     * it was written, which decides when the next is due.
     */
    imageBlobId: v.id("blobs").optional(),
    image: v
      .object({
        bytes: v.number(),
        hash: v.bytes(),
        through: v.commitTs(),
        logBytes: v.number(),
      })
      .optional(),
    createdAt: v.number(),
    updatedAt: v.number(),
  })
    .index("by_fieldid_and_throughcursor", ["fieldId", "throughCursor"])
    .index("by_imageblobid", ["imageBlobId"]),

  /**
   * A retention hold: something in flight — a restore, an export, a reader paging a checkpoint —
   * that still needs one field's history, or one checkpoint of it. Collection never deletes
   * what an unexpired hold names; a hold lapses at `expiresAt`, so an abandoned one pins nothing.
   */
  holds: defineTable({
    fieldId: v.id("fields"),
    reason: retentionReasonValidator,
    checkpointId: v.id("checkpoints").optional(),
    expiresAt: v.number(),
  })
    .index("by_fieldid_and_checkpointid_and_expiresat", ["fieldId", "checkpointId", "expiresAt"])
    .index("by_fieldid_and_expiresat", ["fieldId", "expiresAt"]),

  /** Each pass in flight, by the one key its work names, with where its next step resumes. */
  passes: defineTable({ key: v.string(), work: workValidator }).index("by_key", ["key"]),
  /**
   * The C2 arena's pages, per field: each tree's leaves keyed by position, and under `root` its
   * directories and causal page.
   */
  /**
   * One version of an arena page: written at `since` and, once a later push rewrote or
   * dropped it, superseded at `until`. The versions live at a cursor are the arena of the root
   * recorded there, so every retained root reads with the same code as the live one.
   */
  arenaPages: defineTable({
    fieldId: v.id("fields"),
    tree: v.union(v.literal("values"), v.literal("order"), v.literal("root")),
    position: v.bytes(),
    bytes: v.bytes(),
    since: v.commitTs(),
    until: v.optional(v.commitTs()),
  })
    .index("by_fieldid_and_tree_and_until_and_position", ["fieldId", "tree", "until", "position"])
    .index("by_fieldid_and_tree_and_position_and_since", ["fieldId", "tree", "position", "since"]),

  /**
   * The arena root each push published: `cursor` the commit that published it, which the
   * page versions live then are read at, and `through` the log it holds. Kept back to the newest
   * image cut, as the log is.
   */
  roots: defineTable({
    fieldId: v.id("fields"),
    cursor: v.commitTs(),
    through: v.commitTs(),
    root: arenaValidator,
  }).index("by_fieldid_and_through", ["fieldId", "through"]),

  /**
   * A field's state image being written, a bounded step at a time, at most one per field: the
   * checkpoint it is for, pinned as its commit, log size, clock and values root, which every step
   * reads as they stood then; the blob its chunks go to; and how far its walk has come.
   */
  images: defineTable({
    fieldId: v.id("fields"),
    lineage: v.bytes(),
    through: v.commitTs(),
    logBytes: v.number(),
    clock: v.bytes(),
    values: v.bytes(),
    blobId: v.id("blobs"),
    /** Walking the clock, then the values index; clearing once published or abandoned. */
    phase: v.union(v.literal("clock"), v.literal("values"), v.literal("clear")),
    /** What the clock walk has yet to open, the next last. */
    stack: v.array(v.bytes()),
    /** The values entry the walk took last: the leaf it sits in, and its key. */
    after: v.object({ leaf: v.bytes(), key: v.bytes() }).optional(),
    /** How far the entry after `after` is written, when a step stopped inside it. */
    within: v.object({ held: v.number(), piece: v.number() }).optional(),
    /** The SHA-256 state over the chunks written, each whole, and the bytes written past them. */
    digest: v.bytes(),
    chunks: v.number(),
    tail: v.bytes(),
    /** Whether clearing deletes the blob too: the build was abandoned, or its bytes held already. */
    drop: v.boolean(),
  })
    .index("by_fieldid", ["fieldId"])
    .index("by_blobid", ["blobId"]),

  /** What an image's clock walk has filed once: a context root, or a page of a context's trie. */
  imageMarks: defineTable({ imageId: v.id("images"), key: v.bytes() }).index("by_imageid_and_key", [
    "imageId",
    "key",
  ]),

  /** A content-addressed blob; one an image is still being written to has no hash yet (empty). */
  blobs: defineTable({
    hash: v.bytes(),
    bytes: v.number(),
    chunks: v.number(),
    createdAt: v.number(),
    updatedAt: v.number(),
  }).index("by_hash", ["hash"]),

  chunks: defineTable({
    blobId: v.id("blobs"),
    ordinal: v.number(),
    bytes: v.bytes(),
    hash: v.bytes(),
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
    createdAt: v.number(),
  })
    .index("by_revid", ["revId"])
    .index("by_table_and_rowid_and_revid", ["table", "rowId", "revId"])
    .index("by_table_and_rowid_and_status", ["table", "rowId", "status"])
    .index("by_table_and_rowid_and_createdat_and_revid", ["table", "rowId", "createdAt", "revId"]),
});
