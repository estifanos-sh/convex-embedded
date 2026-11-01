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
import { headFields, versionFields } from "./sequenced/head";
import { handlesValidator, searchValidator } from "./sequenced/handles";
import { memberBucketValidator, storedPageValidator } from "./pages";
import {
  revisionCodeValidator,
  revisionOriginValidator,
  revisionStatusValidator,
} from "../contract/revision";
import type { Refused } from "../../../../docs/spec/search/handles.yaml";
import type { Row } from "../../../../docs/spec/fields/sequencer.yaml";
import type { Mark } from "../../../../docs/spec/search/versions.yaml";
import type { Branches, Expiry } from "../../../../docs/spec/fields/conflicts.yaml";
import type { Carried } from "../../../../docs/spec/fields/lineage.yaml";
import type { Bound, Clock, Counter, Resend } from "../../../../docs/spec/mutations/admission.yaml";
import type { Head } from "../../../../docs/spec/storage/component/heads.md";
import type { Copy } from "../../../../docs/spec/storage/component/rendered.md";
import type { Protocol } from "../../../../docs/spec/storage/component/tables.md";
import type { Ids, Pages } from "../../../../docs/spec/storage/component/versions.md";
import type { Cursor } from "../../../../docs/spec/fields/cost.yaml";
import type { Pairs } from "../../../../docs/spec/sync/reclaim.yaml";
import type { Declared, Frozen, Kept as KeptLaw } from "../../../../docs/spec/sync/reset.md";

/**
 * The collaborative fields a release's schema declares ({@link Declared}): each one's table, name
 * and kind, and whether a search index names it.
 */
export const declaredValidator = v.array(
  v.object({ table: v.string(), field: v.string(), kind: v.any(), searched: v.boolean() }),
);

/**
 * The component's tables ({@link Protocol}): heads ({@link Head}), rendered copies ({@link Copy}),
 * the id index ({@link Ids}) and pages ({@link Pages}); overrides and floors ({@link Branches},
 * {@link Expiry}), each writer's admission ({@link Counter}, {@link Clock}, {@link Bound}) and receipts ({@link Resend}), the
 * rows replicas inserted offline ({@link Carried}), a text's fold cursors ({@link Cursor}) and
 * reclaim ancestry ({@link Pairs}); `searchMarks` holds {@link Mark}, `owed` what {@link Refused}
 * records, `kept` a reset's values ({@link KeptLaw}), `sequencers` the driver's {@link Row}, in the
 * layout a release hands the next ({@link Frozen}).
 */
export default defineSchema({
  /**
   * The sequenced fields (`sequenced/`). A field's head row holds its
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
   * (`sequenced/rendered.ts`): a field's value as a string (a text's own, any other value's Convex
   * JSON) in the nodes of a tree (`sequenced/rope.ts`), each a leaf of its scalars or an interior
   * node naming its children's parts, scalar counts and JSON shapes, its root held by the field's head
   * and the nodes below it here; for a row a replica inserted, the lineage id it minted; and,
   * for each field whose head has moved past seq 0, its start (`start`, the field's name), written
   * once by the transaction that moves it. A row's lineage and starts are one index range no later
   * placement writes, so a read that builds none of a row's fields meets no batch but a field's
   * start.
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
   * A text's id index, one for every version: a row is one bucket of a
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
   * A text's pages: every version of a node of its order tree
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
   * A writer's fold cursor of a text: its `B` at `base` with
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
   * A fold cursor's space a cursor of another base or `since` replaced (`Folds.write`): its pages
   * go in the metered slices that collect the field (`Sweeps`), never in the call replacing it.
   */
  foldSpaces: defineTable({ field: v.string(), space: v.string() }).index("by_field", ["field"]),
  /**
   * A text's standing overrides and own-authored-delete marks (`sequenced/standing.ts`), a row each: written by the placement that places it, deleted by the
   * one whose floor expires it or renamed by a reclaim, so a batch writes the entries it changes. A
   * placement reads the entries its writers' branches read and the writers the floor expires
   * (`by_field_and_writer_and_seq`; an `expiry` row each at seq 0, on `by_field_and_kind_and_pin`),
   * the least floor across writers from their expiry rows (`by_field_and_least`), and a purge
   * whether any entry names a dropped run's ids from the two indexes on the ids an override names, which hold exactly what the index of named ids
   * (`Held.names`) counts. A `B` at a version reads its writer's placed at or below it.
   */
  tracks: defineTable({
    field: v.string(),
    writer: v.string(),
    kind: v.union(v.literal("override"), v.literal("mark"), v.literal("expiry")),
    /** The seq it was placed at; an `expiry` row's, 0. */
    seq: v.number(),
    /** The floor of the record that placed it; an `expiry` row's, the least floor that expires any. */
    pin: v.number(),
    /** The entry (`Standing.encode`); an `expiry` row's, its writer. */
    entry: v.bytes(),
    /** An `expiry` row's: the least floor its writer's overrides were placed on, when it has any. */
    least: v.optional(v.number()),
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
    .index("by_field_and_under", ["field", "under", "underClock"])
    .index("by_field_and_least", ["field", "least"]),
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
   * batch that places a hosted writer's deletes it; a replica's, merged or Head, its replica's
   * later pushes fold on while its device names it pending, so it goes once its device names no
   * counter at or below it (`Release`).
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
     * folds)`, at which every placement of it frames its writer's branch.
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
   * time. A wake that finds it running writes nothing.
   */
  sequencers: defineTable({
    running: v.boolean(),
    /** Each driver a wake starts takes the next term; a stop or resume of an older one is void. */
    term: v.number(),
    /** The job driving now, whose state tells a wake whether the driver still runs. */
    job: v.optional(v.id("_scheduled_functions")),
    /**
     * The search handles the term drives with, which a wake compares with its own and never
     * calls: the term's batches call those their `drive` was handed.
     */
    handles: v.optional(handlesValidator),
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
  floors: defineTable({ field: v.string(), floor: v.number() }).index("by_field_and_floor", [
    "field",
    "floor",
  ]),
  /**
   * A field's sweep (`Sweeps`), present while one is scheduled or running: the floor it collects
   * below. Only the sweep writes it once it stands, so a floor move meets no slice.
   */
  sweeps: defineTable({ field: v.string(), floor: v.number() }).index("by_field", ["field"]),
  detached: defineTable({
    field: v.string(),
    running: v.boolean(),
    job: v.optional(v.id("_scheduled_functions")),
  }).index("by_field", ["field"]),
  /**
   * A searched text's marks: one a version, immutable, the
   * facts settlement reads in place of the version's text: the snapshot its writer read, and the id
   * of the version in the application's `embeddedSearch_<table>`.
   */
  searchMarks: defineTable({
    field: v.string(),
    ts: v.commitTs(),
    snap: v.int64(),
    version: v.string(),
  }).index("by_field_and_ts", ["field", "ts"]),
  /**
   * A settlement a filter write or a row's delete (`gone`) owes, until its `retire` job runs it:
   * where the field's versions go, and the job, which an adopter reads final.
   */
  searchDuties: defineTable({
    field: v.string(),
    ts: v.commitTs(),
    snap: v.int64(),
    gone: v.boolean(),
    search: searchValidator,
    job: v.optional(v.id("_scheduled_functions")),
    /** Whether a deleted row's pass waits for this settlement, which then wakes it. */
    waited: v.optional(v.boolean()),
  }).index("by_field_and_ts", ["field", "ts"]),
  /**
   * What a job left undone because the search handles it was handed name a function a deploy
   * removed (`sequenced/owed.ts`): a settlement whose `retire` was
   * refused, or a deleted row's field whose `reap` was, until a device call's handles run it again.
   */
  owed: defineTable(
    v.union(v.object({ duty: v.id("searchDuties") }), v.object({ field: v.string() })),
  ),
  /**
   * A snapshot's pinned tree, read a page range at a time until the device closes it: one a
   * replica and field, which the replica's next open of the field replaces.
   */
  snapshots: defineTable(versionFields)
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
    mark: v.bytes(),
    prev: v.optional(v.bytes()),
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
   * The Head entry a batch wrote in place of a replica's record its push answered merged, kept
   * past the floor until the replica's release point passes the record (`Release`), so its
   * device's receipt archives the write whenever it asks.
   */
  replaced: defineTable({
    field: v.string(),
    hex: v.string(),
    counter: v.number(),
    entry: v.bytes(),
  })
    .index("by_field_and_hex_and_counter", ["field", "hex", "counter"])
    .index("by_hex_and_counter", ["hex", "counter"]),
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
  /** Each retired replica's writer, in hex (`sequenced/retired.ts`). Never deleted. */
  retired: defineTable({ writer: v.string() }).index("by_writer", ["writer"]),
  /**
   * The writers a replica's root has pushed as, each beside the one it succeeded (`prior`): a
   * reclaim gives the replica a fresh writer under the same root, which takes every run and
   * override of the writers before it as its own. Written once, by the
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
   * Each writer's admission: its cursor, its clock and the
   * counter its device last acknowledged. A replica's writer is its device's; a field's hosted
   * writer has one too.
   */
  admissions: defineTable({
    writer: v.string(),
    /** Absent signed out, and for a hosted writer, whose namespace no replica id derives. */
    identity: v.optional(v.string()),
    readyThrough: v.number(),
    /** The least clock the replica's next record may mint from: its ids are never reused. */
    clock: v.number(),
    /** The newest counter its device acknowledged: its receipts through it are retired. */
    acked: v.optional(v.number()),
    /** A replica's release point: its record rows below it are collected (`Release`). */
    released: v.optional(v.number()),
  }).index("by_writer", ["writer"]),
  /**
   * A writer's receipt its device has not acknowledged, one a record in flight.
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
  pages: defineTable(storedPageValidator.fields)
    .index("by_replicaid_and_identity", ["replicaId", "identity"])
    .index("by_era", ["era"]),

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
   * checkpoints, what the run and its nested calls wrote (a value's head, and its JSON in parts)
   * and the `B` they read (a row's, and its JSON in parts), each read by the call that reads it, and
   * a `sweep` pass deletes them once it ended.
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
    edit: v.optional(v.literal(true)),
  }).index("by_join_and_field", ["join", "table", "rowId", "field"]),
  joinBases: defineTable({
    join: v.id("joins"),
    table: v.string(),
    rowId: v.string(),
    lineage: v.string(),
  }).index("by_join_and_row", ["join", "table", "rowId"]),
  joinParts: defineTable({
    join: v.id("joins"),
    value: v.union(v.id("joinValues"), v.id("joinBases")),
    part: v.number(),
    json: v.string(),
  }).index("by_join_and_value", ["join", "value", "part"]),
  joinEffects: defineTable({ join: v.id("joins"), ...joinEffectValidator.fields }).index(
    "by_join_and_kind",
    ["join", "kind", "ordinal"],
  ),

  /** The component's secret (`Secret`). */
  keys: defineTable({ secret: v.bytes() }),

  /**
   * Each registration group a hold wrote, by its digest (`grant`), and the pages it wrote, kept
   * apart from the pages so a replay of the hold writes nothing; collected with its era.
   */
  redemptions: defineTable({
    grant: v.string(),
    era: v.number(),
    pages: v.array(v.id("pages")),
  })
    .index("by_grant", ["grant"])
    .index("by_era", ["era"]),

  /**
   * The row-sync era, one document once `rows.rotate` first runs (era 0 before): every page
   * belongs to one, and a replica at another is answered the era.
   */
  eras: defineTable({ era: v.number() }),

  /**
   * One document for the state's first stamp and each reset begun (`Stamp`), the latest of which
   * names the state's epoch by its `_id`, random to the deployment: no reset clears it, as none
   * clears lineage or revisions, so a device holding an earlier epoch's state, or another
   * deployment's, finds it moved.
   */
  epochs: defineTable({}),

  /**
   * The wire contract the component's state was written under, one document (`Stamp`): while
   * `resetting`, the reset (`Reset`) is clearing the state another contract wrote, its next slice
   * `job`, the `slice` this row counted, the one that runs.
   */
  contracts: defineTable({
    wire: v.string(),
    resetting: v.boolean(),
    job: v.optional(v.id("_scheduled_functions")),
    slice: v.optional(v.number()),
    /** The contract whose code places the kept values again, once nothing is left to clear. */
    restoring: v.optional(v.string()),
    /** While resetting: the collaborative fields the latest `reset` call's release declares. */
    declared: v.optional(declaredValidator),
  }),

  /**
   * A reset's kept values ({@link KeptLaw}), in the layout a release hands the next
   * ({@link Frozen}): a header (`part` 0) naming the field's row and name, then its Convex JSON in
   * parts.
   */
  kept: defineTable({
    ref: v.string(),
    part: v.number(),
    /** A part's Convex JSON; the header's is empty. */
    json: v.string(),
    table: v.optional(v.string()),
    rowId: v.optional(v.string()),
    name: v.optional(v.string()),
    lineage: v.optional(v.string()),
    /** The header's: the value's JSON, in UTF-8 bytes. */
    bytes: v.optional(v.number()),
    /** The header's: the clock the field's hosted writer had reached, past which its restore mints. */
    clock: v.optional(v.number()),
    /**
     * The header's: the restore that refused it (`State.attempt`), for a value no write places;
     * empty while none has.
     */
    tried: v.optional(v.string()),
    /** The header's, beside `tried`: the lexicon code refusing it, and why. */
    refused: v.optional(v.string()),
    message: v.optional(v.string()),
  })
    .index("by_ref_and_part", ["ref", "part"])
    .index("by_part_and_tried", ["part", "tried"]),

  /**
   * The writes placing a kept value again (`Plan`), as the restoring release authored them: its
   * hosted writer's record changes, the clock they mint from and how many they mint, in order.
   */
  plans: defineTable({
    ref: v.string(),
    write: v.number(),
    changes: v.bytes(),
    clock: v.number(),
    minted: v.number(),
    entries: v.number(),
    rendered: v.number(),
    edits: v.number(),
    levels: v.number(),
    height: v.number(),
  }).index("by_ref_and_write", ["ref", "write"]),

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
   * A row a replica inserted offline: the id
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

  /**
   * A field whose rendered copy an audit found otherwise than its version renders it
   * (`sequenced/audit.ts`), one row a field: where the two first differ and how long each is, or
   * a field too large for a transaction to read whole.
   */
  audits: defineTable({
    field: v.string(),
    table: v.optional(v.string()),
    rowId: v.optional(v.string()),
    name: v.optional(v.string()),
    seq: v.number(),
    kind: v.union(v.literal("mismatch"), v.literal("oversize")),
    at: v.optional(v.number()),
    rendered: v.optional(v.number()),
    version: v.optional(v.number()),
    repaired: v.boolean(),
  }).index("by_field", ["field"]),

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
