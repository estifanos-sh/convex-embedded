import { defineSchema, defineTable } from "convex/server";
import { v } from "convex/values";

import { workValidator } from "./pass";
import { receiptValidator } from "./sequenced/answers";
import { searchValidator } from "./sequenced/search";
import { shapeValidator, storedPageValidator } from "./pages";
import { revisionOriginValidator, revisionStatusValidator } from "../contract/revision";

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
    /**
     * The writer of the newest entry (a Head's, the writer of the record it was written for), and
     * the newest seq any other writer's entry holds.
     */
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
    /**
     * A searched text's plain copy in its app row (AGENTS.md "Search"): the handle of the app's
     * generated internal mutation that writes it, and the row and field it writes, which each
     * batch that moves the text calls in its own transaction.
     */
    search: v.optional(searchValidator),
  }).index("by_field", ["field"]),
  /**
   * Each replicated row's collaborative fields as a hosted read renders them (AGENTS.md "App tables
   * and the component", `sequenced/rendered.ts`): a field's value as a string (a text's own, any
   * other value's Convex JSON) in the nodes of a tree (`sequenced/rope.ts`), each a leaf of its
   * scalars or an interior node naming its children's parts and scalar counts, its root (part 0)
   * holding the head's seq and the next free part; and, for a row a replica inserted, the lineage
   * id it minted. A row's documents are one index range.
   */
  rendered: defineTable(
    v.union(
      v.object({ table: v.string(), rowId: v.string(), lineage: v.string() }),
      v.object({
        table: v.string(),
        rowId: v.string(),
        field: v.string(),
        part: v.number(),
        ref: v.string(),
        seq: v.optional(v.number()),
        next: v.optional(v.number()),
        json: v.optional(v.boolean()),
        text: v.optional(v.string()),
        parts: v.optional(v.array(v.number())),
        counts: v.optional(v.array(v.number())),
      }),
    ),
  )
    .index("by_table_and_rowid_and_field_and_part", ["table", "rowId", "field", "part"])
    .index("by_ref_and_part", ["ref", "part"]),
  /** A field's whole state at `seq`, in parts: a base canonical(S) stands on for a kind other than text. */
  states: defineTable({
    field: v.string(),
    seq: v.number(),
    part: v.number(),
    data: v.bytes(),
  }).index("by_field_and_seq_and_part", ["field", "seq", "part"]),
  /**
   * A record a push compiled and the sequencer has yet to place, or has placed: immutable, so a
   * later push of its replica reads it without conflicting with anything (the sequencer spike). The
   * batch that places a hosted writer's deletes it; a replica's, merged or Head, its replica's later
   * pushes fold on while its device names it pending, so it goes once its device names no counter
   * at or below it (`Release`).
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
    /**
     * The field's edits: the record's when merged, the run's compile otherwise, minted under the
     * record's Head writer (`Writer.head`) from clock 0; empty for a field the record wrote that
     * its run left as `B` held it.
     */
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
  /**
   * A field whose row was deleted, until its pass has deleted what the field holds
   * (`sequenced/detached.ts`): whether a step of the pass is scheduled, or it waits for the last
   * pin, snapshot hold or queued record of the field to go.
   */
  detached: defineTable({ field: v.string(), running: v.boolean() }).index("by_field", ["field"]),
  /** Pages superseded while a snapshot held the tree, collected once no hold remains. */
  garbage: defineTable({
    field: v.string(),
    id: v.bytes(),
    page: v.id("treePages"),
  })
    .index("by_field", ["field"])
    .index("by_field_and_id", ["field", "id"]),
  /**
   * A snapshot's pinned tree, read a page range at a time until the device closes it: one a
   * replica and field, which the replica's next open of the field replaces.
   */
  snapshots: defineTable({
    field: v.string(),
    /** The opening replica's writer, in hex. */
    writer: v.string(),
    seq: v.number(),
    top: v.optional(v.object({ id: v.bytes(), level: v.number() })),
    head: v.optional(v.bytes()),
    count: v.number(),
  })
    .index("by_field_and_writer", ["field", "writer"])
    .index("by_field_and_seq", ["field", "seq"]),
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
        /** A Head entry's: the record it was written for, which its writer's branch holds as its own. */
        head: v.optional(v.object({ writer: v.bytes(), counter: v.number() })),
        changes: v.optional(v.bytes()),
        removed: v.optional(v.string()),
        entry: v.bytes(),
        erased: v.string(),
        length: v.number(),
        /**
         * A record of a kind other than text as its writer's branch replays it: a merged one as
         * authored, a Head as the deployment wrote it.
         */
        own: v.optional(v.bytes()),
      }),
    ),
  }).index("by_field_and_last", ["field", "last"]),
  /**
   * Where the sequencer placed each replica record's write of a field: its entry's seq, merged or
   * the Head written for it. A push of the writer reads the newest below the lowest record its
   * device still names pending in the field, for how far past a record's base the log holds the
   * writer's entries its device already took off its pending list; the sequencer only inserts,
   * and only records at or past that one, so the read meets no batch. A `B` reads the writer's own
   * entries past its base through them, never the other writers' entries between. They are kept
   * with the log, and a batch collects them below its floor.
   */
  placements: defineTable({
    field: v.string(),
    hex: v.string(),
    counter: v.number(),
    seq: v.number(),
    /** The seq the record stands on. */
    base: v.number(),
  })
    .index("by_field_and_hex_and_counter", ["field", "hex", "counter"])
    .index("by_field_and_seq", ["field", "seq"]),
  /**
   * Each replica's pin of each field its device holds (`sequenced/pins.ts`): the seq every record
   * the device may still push of the field stands at or above. A field's floor never passes the
   * lowest. A table of its own, not the replica's admission row, so a batch reading the pins below
   * its floor meets only a replica standing that far behind, never a push.
   */
  pins: defineTable({
    field: v.string(),
    /** The replica's writer, in hex. */
    writer: v.string(),
    seq: v.number(),
  })
    .index("by_writer_and_field", ["writer", "field"])
    .index("by_field_and_seq", ["field", "seq"]),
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
    /** A replica's release point: its record rows below it are collected (`Release`). */
    released: v.optional(v.number()),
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
   * belongs to one, and a replica at another is answered the epoch.
   */
  epochs: defineTable({ epoch: v.number() }),

  /** Each index range shape some page reads; inserted once, never updated. */
  shapes: defineTable(shapeValidator.fields).index("by_table_and_index_and_length", [
    "table",
    "index",
    "length",
  ]),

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
   * A row a replica inserted offline (AGENTS.md "Identity and lifecycle laws", Row lineage): the id
   * the replica minted for it, its lineage id, which names it inside collaborative values and names
   * its fields, the root of the replica whose record's run inserted it, and that record's counter.
   */
  insertions: defineTable({
    table: v.string(),
    rowId: v.string(),
    owner: v.string(),
    counter: v.number(),
    ordinal: v.number(),
    lineage: v.string(),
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
   * The replica root each id prefix belongs to: the root of the replica whose record first
   * inserted a row under it, which every replica a reclaim rotates it to keeps. No other may claim
   * an id under it.
   */
  minters: defineTable({
    prefix: v.string(),
    owner: v.string(),
  }).index("by_prefix", ["prefix"]),

  /** Each pass in flight, by the one key its work names, with where its next step resumes. */
  passes: defineTable({ key: v.string(), work: workValidator }).index("by_key", ["key"]),

  revisions: defineTable({
    revId: v.string(),
    mutationId: v.string(),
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
