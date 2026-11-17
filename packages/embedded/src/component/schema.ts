import { defineSchema, defineTable } from "convex/server";
import { v } from "convex/values";

import { workValidator } from "./pass";
import { receiptValidator } from "./sequenced/answers";
import { containerValidator, entryValidator } from "./sequenced/tree";
import { cursorValidator, pairValidator, versionValidator } from "./chunked/version";
import {
  revisionCodeValidator,
  revisionOriginValidator,
  revisionStatusValidator,
} from "../contract/revision";
import type { Carried } from "../../../../docs/spec/fields/lineage.yaml";
import type { Bound, Clock, Counter, Resend } from "../../../../docs/spec/mutations/admission.yaml";
import type { Protocol } from "../../../../docs/spec/storage/component/tables.md";
import type {
  Control,
  Cursor,
  Fence,
  Keyed,
  Paged,
  Rendered,
  Root,
  Shown,
  Whole,
} from "../../../../docs/spec/fields/log.yaml";
import type { Unwritten } from "../../../../docs/spec/fields/kinds.yaml";

/** {@link Protocol}, {@link Cursor}, {@link Root}, {@link Paged}, {@link Keyed}, {@link Whole}, {@link Rendered}, {@link Shown}, {@link Unwritten}, {@link Control}, {@link Fence}, {@link Counter}, {@link Clock}, {@link Bound}, {@link Resend}, {@link Carried} */
export default defineSchema({
  fieldLog: defineTable({
    field: v.string(),
    ts: v.commitTs(),
    seq: v.number(),
    writer: v.string(),
    counter: v.number(),
    row: v.bytes(),
    refused: v.optional(v.literal(true)),
    rendered: v.optional(v.literal(true)),
    digest: v.optional(v.string()),
    wake: v.optional(v.string()),
  })
    .index("by_cursor", ["field", "ts", "seq"])
    .index("by_dot", ["field", "writer", "counter"])
    .index("by_rendered", ["field", "rendered", "ts", "seq"])
    .index("by_flagged", ["field", "rendered", "writer", "counter"]),
  fieldRoots: defineTable({
    field: v.string(),
    upTo: v.object({ ts: v.commitTs(), seq: v.number() }),
    state: v.bytes(),
    clocks: v.bytes(),
    counts: v.array(v.object({ slot: v.string(), sum: v.string() })),
    floor: v.optional(v.bytes()),
    floored: v.optional(v.commitTs()),
    folded: v.optional(v.array(v.object({ writer: v.string(), counter: v.number() }))),
    seeded: v.optional(v.bytes()),
    remainder: v.optional(v.number()),
    pinned: v.optional(v.bytes()),
    pinners: v.optional(v.array(v.string())),
    purging: v.optional(v.object({ slot: v.string(), after: v.string(), deleted: v.bytes() })),
    moving: v.optional(v.array(v.string())),
    containers: v.array(containerValidator),
    removed: v.optional(v.literal(true)),
    digest: v.optional(v.string()),
    at: v.optional(v.commitTs()),
  })
    .index("by_field", ["field"])
    .index("by_floored", ["field", "floored"]),
  fieldRendered: defineTable({ field: v.string(), shown: v.bytes() }).index("by_field", ["field"]),
  fieldShown: defineTable({ field: v.string(), writer: v.string(), counter: v.number() }).index(
    "by_writer",
    ["field", "writer", "counter"],
  ),
  fieldLive: defineTable({ field: v.string() }).index("by_field", ["field"]),
  fieldControl: defineTable({
    field: v.string(),
    table: v.string(),
    rowId: v.string(),
    name: v.string(),
    term: v.number(),
    job: v.optional(v.string()),
    bound: v.optional(v.commitTs()),
    failure: v.optional(v.object({ code: v.string(), message: v.string() })),
  }).index("by_field", ["field"]),
  fieldFences: defineTable({ table: v.string(), rowId: v.string(), n: v.number() }).index(
    "by_row",
    ["table", "rowId"],
  ),
  fieldNodes: defineTable({
    field: v.string(),
    level: v.number(),
    entries: v.array(entryValidator),
  }).index("by_field", ["field"]),
  fieldPages: defineTable({
    field: v.string(),
    slot: v.string(),
    k: v.string(),
    body: v.string(),
  }).index("by_key", ["field", "slot", "k"]),
  fieldIds: defineTable({
    field: v.string(),
    writer: v.string(),
    lo: v.number(),
    hi: v.number(),
    k: v.string(),
  })
    .index("by_lo", ["field", "writer", "lo"])
    .index("by_k", ["field", "k"]),
  fieldMoves: defineTable({
    field: v.string(),
    k: v.string(),
    moved: v.array(v.object({ writer: v.string(), lo: v.number(), hi: v.number(), k: v.string() })),
  }).index("by_k", ["field", "k"]),
  fieldKeys: defineTable({
    field: v.string(),
    slot: v.string(),
    key: v.string(),
    stamp: v.number(),
    writer: v.string(),
    counter: v.number(),
    index: v.number(),
    value: v.optional(v.any()),
  }).index("by_key", ["field", "slot", "key", "stamp", "writer", "counter", "index"]),
  fieldReached: defineTable({
    field: v.string(),
    slot: v.string(),
    writer: v.string(),
    counter: v.number(),
  }).index("by_slot", ["field", "slot", "writer"]),
  fieldLists: defineTable({
    field: v.string(),
    slot: v.string(),
    ts: v.commitTs(),
    seq: v.number(),
    row: v.bytes(),
  }).index("by_cursor", ["field", "slot", "ts", "seq"]),
  fieldSeeds: defineTable({
    field: v.string(),
    bytes: v.bytes(),
  }).index("by_field", ["field"]),
  fieldSeeded: defineTable({
    field: v.string(),
    slot: v.string(),
    ts: v.int64(),
    seq: v.number(),
    rows: v.number(),
    frontier: v.bytes(),
    stamp: v.number(),
    parts: v.array(v.id("fieldSeeds")),
  }).index("by_slot", ["field", "slot", "ts", "seq"]),

  /**
   * The writers a replica's root has pushed as ({@link Bound}), each beside the one it succeeded
   * (`prior`). Written once, by the writer's first admitted push; never changed.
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
    /** The counter the deployment mints the writer's corrections under (`chunked/`). */
    deployed: v.optional(v.number()),
    /** The newest counter a call of the writer logged on a chunked field: a check whose stale
     * snapshot holds another predates the writer's last call (`chunked/`). */
    logged: v.optional(v.number()),
  }).index("by_writer", ["writer"]),
  /**
   * A writer's receipt its device has not acknowledged, one a record in flight.
   */
  receipts: defineTable({ writer: v.string(), ...receiptValidator.fields }).index(
    "by_writer_and_counter",
    ["writer", "counter"],
  ),
  /** The component's secret (`Secret`). */
  keys: defineTable({ secret: v.bytes() }),

  /**
   * One document for the state's first stamp and each reset begun (`Stamp`), the latest of which
   * names the state's epoch by its `_id`, random to the deployment: no reset clears it, as none
   * clears lineage or revisions, so a device holding an earlier epoch's state, or another
   * deployment's, finds it moved.
   */
  epochs: defineTable({}),

  /**
   * The wire contract the component's state was written under, one document (`Stamp`): while
   * `resetting`, the reset (`Reset`) is clearing the state another contract wrote.
   */
  contracts: defineTable({
    wire: v.string(),
    resetting: v.boolean(),
  }),

  /**
   * The reset's progress, one document beside the `stamp` it runs under (`Stamp.start`): its next
   * slice `job` and the `slice` it counted, the one that runs.
   */
  slices: defineTable({
    stamp: v.id("contracts"),
    job: v.id("_scheduled_functions"),
    slice: v.number(),
  }),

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

  revisions: defineTable({
    revId: v.string(),
    mutationId: v.string(),
    table: v.string(),
    rowId: v.string(),
    origin: revisionOriginValidator,
    status: revisionStatusValidator,
    parentRevId: v.string().optional(),
    value: v.bytes().optional(),
    deleted: v.boolean(),
    createdAt: v.number(),
    code: revisionCodeValidator.optional(),
    data: v.any().optional(),
  })
    .index("by_revid", ["revId"])
    .index("by_table_and_rowid_and_revid", ["table", "rowId", "revId"])
    .index("by_table_and_rowid_and_status", ["table", "rowId", "status"])
    .index("by_table_and_rowid_and_createdat_and_revid", ["table", "rowId", "createdAt", "revId"]),
  /** A field's control: its containers' routers, its root's head chunk, and its owner chain
   * (`chunked/`). */
  chunkHeads: defineTable({
    field: v.string(),
    table: v.string(),
    rowId: v.string(),
    name: v.string(),
    version: versionValidator,
    /** The version the application row's entry carries: the one a fold last wrote there
     * (docs/spec/fields/merge.yaml, Versioned). */
    row: v.optional(versionValidator),
    digest: v.string(),
    router: v.bytes(),
    head: v.bytes(),
    /** A list's or tree's id index, or a keyed root's directory, beside its router. */
    directory: v.optional(v.bytes()),
    /** Each container a declared map nests, by its address (docs/spec/fields/kinds.yaml,
     * Nesting): its router and the directory beside it; its chunks are bodies. */
    nested: v.optional(
      v.array(
        v.object({
          address: v.array(v.string()),
          router: v.bytes(),
          directory: v.optional(v.bytes()),
        }),
      ),
    ),
    next: v.number(),
    writers: v.number(),
    bytes: v.number(),
    seed: v.string(),
    cursor: cursorValidator,
    job: v.optional(v.string()),
    bound: v.optional(v.commitTs()),
    narrowed: v.optional(v.number()),
    wedge: v.optional(v.object({ code: v.string(), digest: v.string() })),
  }).index("by_field", ["field"]),
  chunkBodies: defineTable({ field: v.string(), inc: v.number(), chunk: v.bytes() }).index(
    "by_inc",
    ["field", "inc"],
  ),
  chunkMaps: defineTable({ field: v.string(), inc: v.number(), map: v.bytes() }).index("by_inc", [
    "field",
    "inc",
  ]),
  chunkNames: defineTable({ field: v.string(), writer: v.string(), index: v.number() }).index(
    "by_writer",
    ["field", "writer"],
  ),
  /** A call's records on a field: the log a fold reads past the control's cursor, and its
   * writer's status entry while it is the writer's first own row by `by_own`. */
  chunkRows: defineTable({
    field: v.string(),
    ts: v.commitTs(),
    seq: v.number(),
    writer: v.string(),
    records: v.bytes(),
    /** The last counter a narrowed fold folded of this row, the cursor's `through`. */
    through: v.optional(v.number()),
    pair: v.optional(pairValidator),
    seed: v.optional(v.string()),
    wake: v.optional(v.string()),
    /** A hosted run's row: the table its field's row is in, which the table pass reads by. */
    hosted: v.optional(v.string()),
  })
    .index("by_cursor", ["field", "ts", "seq"])
    .index("by_own", ["field", "writer", "ts", "seq"])
    .index("by_hosted", ["hosted", "field", "ts", "seq"]),
  chunkMarkers: defineTable({
    writer: v.string(),
    field: v.string(),
    flipped: v.array(v.object({ counter: v.number(), code: v.string() })),
  }).index("by_writer", ["writer"]),
  chunkHosted: defineTable({ field: v.string(), counter: v.number() }).index("by_field", ["field"]),
});
