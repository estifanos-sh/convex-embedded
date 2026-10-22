import { defineSchema, defineTable } from "convex/server";
import { v } from "convex/values";

import {
  checkpointValidator,
  countersValidator,
  joinEffectValidator,
  joinReplayValidator,
  joinRowValidator,
} from "./joins";
import { workValidator } from "./pass";
import { receiptValidator } from "./sequenced/answers";
import { headFields } from "./sequenced/head";
import { memberBucketValidator, shapeValidator, storedPageValidator } from "./pages";
import {
  revisionCodeValidator,
  revisionOriginValidator,
  revisionStatusValidator,
} from "../contract/revision";

export default defineSchema({
  /**
   * The sequenced fields (docs/laws/component.md, `sequenced/`). A field's head row holds its
   * kind, its seq, the writers of its newest entries and its version's tops, whose pages
   * (`orderPages`, `viewPages`) and versions (`versions`) are documents of their own. Its log and
   * each writer's admission cursor and receipts are documents of their own. Only the sequencer and
   * a hosted write move a head row, so pushes never conflict; a push writes one only to start it.
   */
  heads: defineTable(headFields)
    .index("by_field", ["field"])
    .index("by_table_and_rowid_and_name", ["table", "rowId", "name"]),
  /**
   * Each replicated row's collaborative fields as a hosted read renders them
   * (docs/laws/component.md, `sequenced/rendered.ts`): a field's value as a string (a text's own, any
   * other value's Convex JSON) in the nodes of a tree (`sequenced/rope.ts`), each a leaf of its
   * scalars or an interior node naming its children's parts, scalar counts and JSON shapes, its root (part 0)
   * holding the head's seq and the next free part; for a row a replica inserted, the lineage id it
   * minted; and, for each field whose head has moved past seq 0, its start (`start`, the field's
   * name), written once by the transaction that moves it. A row's lineage and starts are one index
   * range no later placement writes, so a read that builds none of a row's fields meets no batch
   * but a field's start.
   */
  rendered: defineTable(
    v.union(
      v.object({ table: v.string(), rowId: v.string(), lineage: v.string() }),
      v.object({ table: v.string(), rowId: v.string(), start: v.string(), ref: v.string() }),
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
        shapes: v.optional(v.array(v.number())),
      }),
    ),
  )
    .index("by_table_and_rowid_and_field_and_part", ["table", "rowId", "field", "part"])
    .index("by_ref_and_part", ["ref", "part"]),
  /**
   * A text's id index (docs/laws/component.md), one for every version: a row is one bucket of a
   * writer's clocks at one level (`sequenced/segments.ts`) as the version `from` left it, every
   * piece of the writer's clocks there and the position of the order leaf page holding it. A
   * version writes a row for each bucket whose pieces it changed and never changes one; the row
   * it replaced is named in its retirement entry. So the id at version V is in the page the newest
   * row at or below V of its bucket names, one read a level (`sequenced/ids.ts`), and collection
   * deletes only rows a newer one at or below the floor's version replaced, which no read of a
   * retained version reaches.
   */
  ids: defineTable({
    field: v.string(),
    writer: v.string(),
    level: v.number(),
    bucket: v.number(),
    from: v.number(),
    pieces: v.bytes(),
  }).index("by_field_and_writer_and_level_and_bucket_and_from", [
    "field",
    "writer",
    "level",
    "bucket",
    "from",
  ]),
  /**
   * A text's pages (docs/laws/component.md): every version of a node of its order tree
   * (`orderPages`) or view tree (`viewPages`) is a row at its tree position, written once at the
   * seq `from` of the version that made it and never written again. A parent names its children's
   * exact keys (position and `from`), so a reader follows keys from a version's root and reads no
   * range a batch writes; the version that replaces a row names it in `pageRetirements`, which
   * collection reads. `space` is the shared tree's (`""`) or a writer's fold's.
   */
  orderPages: defineTable({
    field: v.string(),
    space: v.string(),
    position: v.bytes(),
    from: v.number(),
    data: v.bytes(),
  }).index("by_field_and_space_and_position_and_from", ["field", "space", "position", "from"]),
  viewPages: defineTable({
    field: v.string(),
    space: v.string(),
    position: v.bytes(),
    from: v.number(),
    data: v.bytes(),
  }).index("by_field_and_space_and_position_and_from", ["field", "space", "position", "from"]),
  /**
   * The page rows and `ids` rows each version of a text replaced, retired at its seq
   * (`retiredAt`): insert-only, one document a batch but for a batch past one document's bound
   * (`chunk`). Only collection reads it, deleting the rows and the entry once no retained version
   * reads below `retiredAt`.
   */
  pageRetirements: defineTable({
    field: v.string(),
    retiredAt: v.number(),
    chunk: v.number(),
    pages: v.array(v.union(v.id("orderPages"), v.id("viewPages"), v.id("ids"))),
  }).index("by_field_and_retiredAt", ["field", "retiredAt"]),
  /**
   * A writer's fold cursor of a text (docs/laws/fields.md, the base `B`): its `B` at `base` with
   * its pending records `since..through` folded (`folded` of them, at floor `pin`), as a root in
   * the page codec over its own space of rows (`space`, `fold:` and the row's id), which reads the
   * shared tree's rows it did not change. A push call its meter cut writes it, and the next resumes
   * from it.
   */
  folds: defineTable({
    field: v.string(),
    writer: v.string(),
    space: v.string(),
    base: v.number(),
    since: v.number(),
    through: v.number(),
    folded: v.number(),
    pin: v.number(),
    roots: v.bytes(),
    tracks: v.bytes(),
    rich: v.optional(v.boolean()),
  })
    .index("by_field_and_writer", ["field", "writer"])
    .index("by_field_and_base", ["field", "base"]),
  /**
   * A fold cursor's space a cursor of another base or `since` replaced (`Folds.write`): its pages go
   * in the metered slices that collect the field (`Sweeps`), never in the call replacing it.
   */
  foldSpaces: defineTable({ field: v.string(), space: v.string() }).index("by_field", ["field"]),
  /**
   * A text's standing overrides and own-authored-delete marks (docs/laws/conflicts.md, Branches;
   * `sequenced/standing.ts`), a row each: written by the placement that places it, deleted by the
   * one whose floor expires it or renamed by a reclaim, so a batch writes the entries it changes. A
   * placement reads the writers it places and those the floor expires
   * (`by_field_and_writer_and_seq`, `by_field_and_seq`), the least floor across writers from
   * `by_field_and_kind_and_pin`, and a purge whether any entry names a dropped run's ids from the
   * two indexes on the ids an override names, which hold exactly what the index of named ids
   * (`Held.names`) counts. A `B` at a version reads its writer's placed at or below it.
   */
  tracks: defineTable({
    field: v.string(),
    writer: v.string(),
    kind: v.union(v.literal("override"), v.literal("mark")),
    /** The seq it was placed at. */
    seq: v.number(),
    /** The floor of the record that placed it. */
    pin: v.number(),
    /** The entry (`Standing.encode`). */
    entry: v.bytes(),
    /** An override's run's first item and its placement, each as its writer and clock. */
    first: v.optional(v.string()),
    firstClock: v.optional(v.number()),
    under: v.optional(v.string()),
    underClock: v.optional(v.number()),
  })
    .index("by_field_and_writer_and_seq", ["field", "writer", "seq"])
    .index("by_field_and_seq", ["field", "seq"])
    .index("by_field_and_kind_and_pin", ["field", "kind", "pin"])
    .index("by_field_and_first", ["field", "first", "firstClock"])
    .index("by_field_and_under", ["field", "under", "underClock"]),
  /** A text's version root at every batch boundary: its order and view tops at `seq`. */
  versions: defineTable({
    field: v.string(),
    seq: v.number(),
    /** A text's version tops (`sequence/v2/roots.ts`): the order's, the view's and the marks'. */
    roots: v.optional(v.bytes()),
    /** Any other kind's version tops (`Field.persist`), whose pages it reads in part. */
    tops: v.optional(v.bytes()),
    /** Beside them, its history containers' overrides and marks (`Field.lists`). */
    lists: v.optional(v.bytes()),
    /** Any other kind's root at `seq`, which a snapshot's open answers reading none of its pages. */
    root: v.optional(v.bytes()),
    /**
     * The stored pages a `B` at it reads whole, a read each: a text's view pages, any other kind's
     * every page its tops reach.
     */
    pages: v.number(),
    /** A rich text's: its roots name a mark view too. */
    rich: v.optional(v.boolean()),
  }).index("by_field_and_seq", ["field", "seq"]),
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
     * A text's, and only a text's: the record's floor, `min(base, bases of the writer's records it
     * folds)`, at which every placement of it frames its writer's branch (docs/laws/conflicts.md,
     * Branches).
     */
    pin: v.optional(v.number()),
    /**
     * The field's edits: the record's when merged, the run's compile otherwise, minted under the
     * record's Head writer (`Writer.head`) from clock 0; empty for a field the record wrote that
     * its run left as `B` held it.
     */
    changes: v.bytes(),
    /** An old-engine text's: what the changes' deletes take from `B`. */
    removed: v.optional(v.string()),
    /** A kind other than text: the repairs its `B` made of its writer's earlier records (`Fix`). */
    fixes: v.optional(v.bytes()),
  })
    .index("by_hex_and_counter_and_field", ["hex", "counter", "field"])
    .index("by_field_and_hex_and_counter", ["field", "hex", "counter"]),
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
    /** The record's writer, in hex, and counter: a snapshot's open reads a writer's in one range. */
    hex: v.string(),
    counter: v.number(),
    /** The oldest seq its placement reads the log from: the log is kept down to it. */
    needs: v.number(),
    /** The release point its push moved its replica's to, which the batch placing it collects below. */
    released: v.optional(v.number()),
  })
    .index("by_field", ["field"])
    .index("by_field_and_needs", ["field", "needs"])
    .index("by_record", ["record"])
    .index("by_field_and_hex_and_counter", ["field", "hex", "counter"]),
  /**
   * The ids a queued text record names, one row each (`Named`): an insert's origins and a delete
   * range's ends. A tombstone any of them names is never dropped while the record waits. Written
   * with the queue row and deleted with it, so a batch reads the names of the runs it would drop.
   */
  queueNames: defineTable({
    field: v.string(),
    writer: v.string(),
    clock: v.number(),
    entry: v.id("queue"),
  })
    .index("by_field_and_writer_and_clock", ["field", "writer", "clock"])
    .index("by_entry", ["entry"]),
  /**
   * A field whose row was deleted, until its pass has deleted what the field holds
   * (`sequenced/detached.ts`): whether a step of the pass is scheduled, or it waits for the last
   * pin, snapshot hold or queued record of the field to go.
   */
  /**
   * A field's floor (`Floors`): the log is kept from it, the oldest base the copy keeps, and below
   * no held seq. A row of its own, so moving it meets no hosted write or push; absent is 0.
   */
  floors: defineTable({ field: v.string(), floor: v.number() }).index("by_field", ["field"]),
  /**
   * A field's sweep (`Sweeps`), present while one is scheduled or running: the floor it collects
   * below. Only the sweep writes it once it stands, so a floor move meets no slice.
   */
  sweeps: defineTable({ field: v.string(), floor: v.number() }).index("by_field", ["field"]),
  detached: defineTable({ field: v.string(), running: v.boolean() }).index("by_field", ["field"]),
  /**
   * A snapshot's pinned tree, read a page range at a time until the device closes it: one a
   * replica and field, which the replica's next open of the field replaces.
   */
  snapshots: defineTable({
    field: v.string(),
    /** The opening replica's writer, in hex. */
    writer: v.string(),
    seq: v.number(),
    /** A text's version tops at `seq` (`sequence/v2/roots.ts`). */
    roots: v.optional(v.bytes()),
    /** Any other kind's version tops at `seq` (`Field.persist`). */
    tops: v.optional(v.bytes()),
    count: v.number(),
  })
    .index("by_writer_and_field", ["writer", "field"])
    .index("by_field_and_seq", ["field", "seq"]),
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
        /** A text record's floor, at which its writer's branch places it as its own. */
        pin: v.optional(v.number()),
        /**
         * A record of a kind other than text's first clock (0 for a Head), from which its writer's
         * branch mints the items it places as its own.
         */
        clock: v.optional(v.number()),
        removed: v.optional(v.string()),
        entry: v.bytes(),
        /** An old-engine text's: what the entry erased and the text's length after it. */
        erased: v.optional(v.string()),
        length: v.optional(v.number()),
        /**
         * A record of a kind other than text as its writer's branch replays it: a merged one as
         * authored, a Head as the deployment wrote it.
         */
        own: v.optional(v.bytes()),
      }),
    ),
  }).index("by_field_and_last", ["field", "last"]),
  /**
   * Where a batch placed each replica record's write of a field: its entry's seq, merged or the
   * Head written for it. Only batches insert, and a push reads one by its exact record, never a
   * range, so a batch placing other records meets no push; swept with the log below the floor.
   */
  placements: defineTable({
    field: v.string(),
    hex: v.string(),
    counter: v.number(),
    seq: v.number(),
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
   * The writers a replica's root has pushed as, each beside the one it succeeded (`prior`): a
   * reclaim gives the replica a fresh writer under the same root, which takes every run and
   * override of the writers before it as its own (docs/laws/retention.md). Written once, by the
   * writer's first admitted push; never changed.
   */
  ancestry: defineTable({
    root: v.string(),
    writer: v.bytes(),
    hex: v.string(),
    prior: v.optional(v.bytes()),
  })
    .index("by_root", ["root"])
    .index("by_hex", ["hex"]),
  /**
   * Each writer's admission (docs/laws/admission.md): its cursor, its clock and the counter its
   * device last acknowledged. A replica's writer is its device's; a field's hosted writer has one
   * too.
   */
  admissions: defineTable({
    writer: v.string(),
    readyThrough: v.number(),
    /** The least clock the replica's next record may mint from: its ids are never reused. */
    clock: v.number(),
    /** The newest counter its device acknowledged: its receipts through it are retired. */
    acked: v.optional(v.number()),
    /** A replica's release point: its record rows below it are collected (`Release`). */
    released: v.optional(v.number()),
  }).index("by_writer", ["writer"]),
  /**
   * A writer's receipt its device has not acknowledged, one a record in flight
   * (docs/laws/admission.md, Receipts).
   */
  receipts: defineTable({ writer: v.string(), ...receiptValidator.fields }).index(
    "by_writer_and_counter",
    ["writer", "counter"],
  ),
  /**
   * One run of a replicated query a replica holds: a `paginate` window pinned by `cursor` and
   * `endCursor` (open-ended once `null`), or a whole unpaginated query. `lo`, `hi` and `edge` are
   * its paginated read's coverage and the boundary its successor starts from.
   */
  pages: defineTable(storedPageValidator.fields),

  /**
   * A page's members in buckets (`Pages`): each row it holds and the hash of the body the replica
   * last took up of it, so an ack writes the buckets of the rows it changed, never the page's
   * others. Deleted with the page by its prune pass, or with its collection.
   */
  members: defineTable(memberBucketValidator.fields).index("by_pageid_and_bucket", [
    "pageId",
    "bucket",
  ]),

  /**
   * Each replicated mutation run whose nested calls join its capture (`server/run.ts`,
   * `joins.ts`): a row only the run's own transaction holds, made at its first nested call and
   * deleted before it ends, so no call from outside that transaction can join it. It holds how far
   * the run has gone and, for a device's record, what its nested calls read of the replay; the
   * rows below hold the replay's fields (each one's base and whether the record writes it) and
   * checkpoints, and what the run and its nested calls wrote (a value's head, and its JSON in
   * parts), each read by the call that reads it, and a `sweep` pass deletes them once it ended.
   */
  joins: defineTable({ counters: countersValidator, replay: v.optional(joinReplayValidator) }),
  joinFields: defineTable({
    join: v.id("joins"),
    ref: v.string(),
    seq: v.optional(v.number()),
    written: v.boolean(),
  }).index("by_join_and_ref", ["join", "ref"]),
  joinCheckpoints: defineTable({
    join: v.id("joins"),
    ordinal: v.number(),
    checkpoint: checkpointValidator,
  }).index("by_join_and_ordinal", ["join", "ordinal"]),
  joinRows: defineTable({ join: v.id("joins"), ...joinRowValidator.fields }).index(
    "by_join_and_row",
    ["join", "table", "rowId"],
  ),
  joinValues: defineTable({
    join: v.id("joins"),
    table: v.string(),
    rowId: v.string(),
    field: v.string(),
    order: v.number(),
    stamp: v.number(),
    bytes: v.number(),
    edit: v.optional(v.literal(true)),
  }).index("by_join_and_field", ["join", "table", "rowId", "field"]),
  joinParts: defineTable({
    join: v.id("joins"),
    value: v.id("joinValues"),
    part: v.number(),
    json: v.string(),
  }).index("by_join_and_value", ["join", "value", "part"]),
  joinEffects: defineTable({ join: v.id("joins"), ...joinEffectValidator.fields }).index(
    "by_join_and_kind",
    ["join", "kind", "ordinal"],
  ),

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

  /**
   * Whether a page must run again, kept apart from the page so the fan marks it without reading
   * its members (`Flags`).
   */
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
   * One topic a clean page's reads depend on and the keys `lo < key <= hi` it covered there, filed
   * in the range it reads (`Holders`), which every holder of that range on the topic shares.
   */
  holders: defineTable({
    topic: v.bytes(),
    /** The table the topic reads, which `rows.touch` finds it by. */
    table: v.string(),
    replicaId: v.string(),
    lo: v.bytes(),
    hi: v.bytes(),
    range: v.id("ranges"),
    pageId: v.id("pages"),
    /** The page's generation that filed it; an earlier one than its flag's is stale. */
    generation: v.number(),
    /** The digest of its topic, table and range (`Holders.digest`). */
    digest: v.string(),
  })
    .index("by_topic", ["topic"])
    .index("by_range", ["range"])
    .index("by_pageid_and_digest", ["pageId", "digest"])
    .index("by_pageid_and_generation", ["pageId", "generation"])
    .index("by_table", ["table"]),

  /**
   * A range `lo < key <= hi` some holder on a topic reads (`Holders`), shared by every holder
   * reading it and deleted with its last. The ranges ending at one key are a group, its least
   * `lo` the first of `by_topic_and_hi_and_lo`, which the topic's end tree holds (`ends`).
   */
  ranges: defineTable({
    topic: v.bytes(),
    lo: v.bytes(),
    hi: v.bytes(),
    /**
     * The end tree's leaf holding its group while it is its group's least range; a holder of the
     * range holds its keys and more, so the id keeps a range within a document.
     */
    leaf: v.optional(v.id("ends")),
  }).index("by_topic_and_hi_and_lo", ["topic", "hi", "lo"]),

  /**
   * A node of a topic's end tree (`Ends`): at level 0 each entry a group of the topic's ranges, its
   * end key, its least `lo` and its least range; above it each entry a child node, a separator
   * below its keys and the least under it. Keys are kept to their first `Ends.PREFIX` bytes, so a
   * node stays within a document whatever keys it holds. Every node but the root names its parent,
   * and the root is the topic's one node at its highest level.
   */
  ends: defineTable({
    topic: v.bytes(),
    level: v.number(),
    parent: v.optional(v.id("ends")),
    entries: v.array(
      v.object({
        key: v.bytes(),
        least: v.bytes(),
        child: v.optional(v.id("ends")),
        range: v.optional(v.id("ranges")),
      }),
    ),
  }).index("by_topic_and_level", ["topic", "level"]),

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
   * A row a replica inserted offline (docs/laws/identity.md, Row lineage): the id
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
    code: revisionCodeValidator.optional(),
    data: v.any().optional(),
  })
    .index("by_revid", ["revId"])
    .index("by_table_and_rowid_and_revid", ["table", "rowId", "revId"])
    .index("by_table_and_rowid_and_status", ["table", "rowId", "status"])
    .index("by_table_and_rowid_and_createdat_and_revid", ["table", "rowId", "createdAt", "revId"]),
});
