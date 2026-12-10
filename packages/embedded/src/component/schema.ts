import { defineSchema, defineTable } from "convex/server";
import { v } from "convex/values";

import { handlesValidator } from "./handles";
import { workValidator } from "./pass";
import { receiptValidator } from "./sequenced/answers";
import { containerValidator, entryValidator } from "./sequenced/tree";
import { keptValidator } from "./chunked/applied";
import { cursorValidator, pairValidator, versionValidator } from "./chunked/version";
import {
  revisionCodeValidator,
  revisionOriginValidator,
  revisionStatusValidator,
} from "../contract/revision";
import type { Front } from "../../../../docs/spec/fields/conflicts.yaml";
import type { Carried } from "../../../../docs/spec/fields/lineage.yaml";
import type {
  Bound,
  Clock,
  Counter,
  Resend,
  Retired,
} from "../../../../docs/spec/mutations/admission.yaml";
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
import type {
  Appended,
  Invited,
  Reappended,
  Retained,
  Sealer,
  Staged,
  Succeeded,
} from "../../../../docs/spec/sync/keys.yaml";
import type {
  Members,
  Moved,
  Ranked,
  Signed,
  Superseded as SupersededLaw,
} from "../../../../docs/spec/sync/peers.yaml";
import type { Sealed } from "../../../../docs/spec/sync/reclaim.yaml";
import type { Validated } from "../../../../docs/spec/sync/reset.md";
import { recipientValidator } from "./keyring";
import { stagingStateValidator } from "./staged";
import { contractStatusValidator, sliceStatusValidator } from "./stamped";

/** {@link Protocol}, {@link Cursor}, {@link Root}, {@link Paged}, {@link Keyed}, {@link Whole}, {@link Rendered}, {@link Shown}, {@link Unwritten}, {@link Control}, {@link Fence}, {@link Counter}, {@link Clock}, {@link Bound}, {@link Resend}, {@link Carried}, {@link Appended}, {@link Invited}, {@link Reappended}, {@link Retained}, {@link Sealer}, {@link Staged}, {@link Succeeded}, {@link Members}, {@link Moved}, {@link Ranked}, {@link SupersededLaw}, {@link Signed}, {@link Retired}, {@link Front}, {@link Sealed}, {@link Validated} */
export default defineSchema({
  fieldLog: defineTable({
    field: v.string(),
    table: v.string(),
    rowId: v.string(),
    ts: v.commitTs(),
    seq: v.number(),
    writer: v.string(),
    counter: v.number(),
    row: v.bytes(),
    lead: v.bytes(),
    verdict: v.optional(v.union(v.literal("rendered"), v.literal("refused"))),
    digest: v.optional(v.string()),
    wake: v.optional(v.string()),
    /** {@link Ranked} */
    room: v.optional(v.bytes()),
  })
    .index("by_cursor", ["field", "ts", "seq"])
    .index("by_row", ["table", "rowId", "ts", "seq"])
    .index("by_dot", ["field", "writer", "counter"])
    .index("by_rendered", ["field", "verdict", "ts", "seq"])
    .index("by_flagged", ["field", "verdict", "writer", "counter"]),
  /**
   * The greatest clock the deployment's writer minted in a field a reset cleared, kept past it so
   * the field's next start mints past every `_id` read before (docs/spec/sync/reset.md, Ids); the
   * start takes it, and the collection of the field's row deletes it (docs/spec/fields/log.yaml,
   * Collected).
   */
  fieldClocks: defineTable({ field: v.string(), clock: v.number() }).index("by_field", ["field"]),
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
    reclaim: v.optional(
      v.union(
        v.object({
          kind: v.literal("paused"),
          slot: v.string(),
          after: v.string(),
          deleted: v.bytes(),
        }),
        v.object({ kind: v.literal("pinned"), deleted: v.bytes(), pinners: v.array(v.string()) }),
      ),
    ),
    moving: v.optional(v.array(v.string())),
    containers: v.array(containerValidator()),
    removed: v.optional(v.literal(true)),
    digest: v.optional(v.string()),
    at: v.optional(v.commitTs()),
  })
    .index("by_field", ["field"])
    .index("by_floored", ["field", "floored"]),
  fieldRendered: defineTable({ field: v.string(), shown: v.bytes() }).index("by_field", ["field"]),
  fieldLive: defineTable({ field: v.string() }).index("by_field", ["field"]),
  fieldControl: defineTable({
    field: v.string(),
    table: v.string(),
    rowId: v.string(),
    name: v.string(),
  })
    .index("by_field", ["field"])
    .index("by_row", ["table", "rowId"]),
  /**
   * The settle of an application row's collaborative fields, field-log and held alike, one document
   * a row: the `link` that owns its folds and its bound, with the slice it folds while it narrows a
   * failed fold, through which no hold folds its own rows, or the wedge; the term a flip names, the
   * key `(ts, seq)` its last fold folded every field through, and the fields a step waits in
   * ({@link Control}).
   */
  rowControls: defineTable({
    table: v.string(),
    rowId: v.string(),
    term: v.number(),
    /** `digest`: the wedge pair the settle failed under, which every settle under the same pair
     * exits on (docs/spec/fields/log.yaml, Wedged). */
    link: v.union(
      v.object({ kind: v.literal("idle") }),
      v.object({
        kind: v.literal("linked"),
        job: v.string(),
        bound: v.commitTs(),
        narrowed: v.optional(v.number()),
      }),
      v.object({
        kind: v.literal("wedged"),
        code: v.string(),
        message: v.string(),
        digest: v.string(),
      }),
    ),
    through: v.optional(v.object({ ts: v.commitTs(), seq: v.number() })),
    moved: v.optional(v.array(v.object({ field: v.string(), name: v.string() }))),
  }).index("by_row", ["table", "rowId"]),
  fieldFences: defineTable({ table: v.string(), rowId: v.string(), at: v.commitTs() }).index(
    "by_row",
    ["table", "rowId", "at"],
  ),
  fieldNodes: defineTable({
    field: v.string(),
    level: v.number(),
    entries: v.array(entryValidator()),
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
   * (`prior`). Written once, by the writer's first admitted push; never changed, so an identity
   * read reads it by `hex` where no push writes (docs/spec/sync/drift.yaml, Diverged).
   */
  ancestry: defineTable({
    root: v.string(),
    writer: v.bytes(),
    hex: v.string(),
    prior: v.optional(v.bytes()),
    /** {@link Front}: the partition key the writer registered under, absent signed out; the low
     * its first push stated; and the commit that registered it. */
    identity: v.optional(v.string()),
    base: v.optional(v.number()),
    ts: v.optional(v.commitTs()),
    /** {@link Moved}: the push of `prior` its push 0 took over, where its rotation moved any. */
    from: v.optional(v.number()),
  })
    .index("by_root", ["root"])
    .index("by_hex", ["hex"])
    .index("by_identity", ["identity", "ts"])
    .index("by_prior", ["prior"]),
  /**
   * Each writer's admission: its cursor, its clock, the counter its device last acknowledged,
   * and its session chain at its cursor. A replica's writer is its device's; a field's hosted
   * writer has one too. Indexed by its cursor within its writer, so an identity read reads it only
   * below the counter it names, which no push admitted past that moves
   * (docs/spec/sync/drift.yaml, Diverged).
   */
  admissions: defineTable({
    writer: v.string(),
    /** Absent signed out, and for a hosted writer, whose namespace no replica id derives. */
    identity: v.optional(v.string()),
    /** The root its first admitted push named, which binds it (`Bound`): absent for a hosted
     * writer, which no root owns. */
    root: v.optional(v.string()),
    readyThrough: v.number(),
    /**
     * The author's session chain through its frame at `readyThrough`, as that record's push
     * stated it: absent where the push stated none.
     */
    chain: v.optional(v.bytes()),
    /** The least clock the replica's next record may mint from: its ids are never reused. */
    clock: v.number(),
    /** The newest counter its device acknowledged: its receipts through it are retired. */
    acked: v.optional(v.number()),
    /** The counter the deployment mints the writer's corrections under (`chunked/`). */
    deployed: v.optional(v.number()),
    /** The newest counter a call of the writer logged on a chunked field: a check whose stale
     * snapshot holds another predates the writer's last call (`chunked/`). */
    logged: v.optional(v.number()),
    /** The greatest low its pushes stated: every frame of the writer still to come is stamped past
     * it ({@link Front}). */
    low: v.optional(v.number()),
    /** A later writer of its root named it retired: nothing more of it is admitted ({@link Sealed}). */
    sealed: v.optional(v.literal(true)),
  }).index("by_writer", ["writer", "readyThrough"]),
  /**
   * A writer's receipts its device has not acknowledged, one document a component call that
   * settled records, holding each of its counters from `from` in order under its last, `through`,
   * which a document filed again in its place keeps ({@link Resend}, {@link Retired}); a receipt
   * past a document's bounds alone goes as `parts` documents of its counter, the first naming how
   * many, each holding its lists' next slice.
   */
  receipts: defineTable({
    writer: v.string(),
    from: v.number(),
    through: v.number(),
    entries: v.array(receiptValidator()),
    parts: v.optional(v.number()),
  }).index("by_writer_and_through_and_from", ["writer", "through", "from"]),
  /** The component's secret (`Secret`). */
  keys: defineTable({ secret: v.bytes() }),

  /**
   * The wire contract the component's state was written under, one document (`Stamp`): while its
   * `status` is `reset`, the reset (`Reset`) is clearing the state another contract wrote; `wire` empty
   * for an epoch begun before any stamp. `epoch` names the state's epoch, begun by its first stamp
   * or the latest reset, random to the deployment: no reset clears it, as none clears lineage or
   * revisions, so a device holding an earlier epoch's state, or another deployment's, finds it
   * moved; `first` while no reset began one. One row, so a push's admit reads the stamp and the
   * epoch together.
   */
  contracts: defineTable({
    wire: v.string(),
    status: contractStatusValidator(),
    /** The application's mutations a reset schedules, as function handles
     * (docs/spec/sync/reset.md, Minted, Folded). */
    handles: v.optional(handlesValidator()),
  }),

  /**
   * The dictionary index the latest reset minted the rows' items again under, one document, which
   * every later reset mints past and every field's dictionary indexes its writers past
   * (docs/spec/sync/reset.md, Ids): apart from the `contracts` row, which an operator's import of
   * the stamp replaces whole, and cleared by no reset.
   */
  minted: defineTable({ index: v.number() }),

  /**
   * The answered writes of one log row (`row`, its id) a reset cleared unfolded, its field wedged:
   * the writer (hex), the field, the records' counters and their code, no content
   * (docs/spec/sync/reset.md, Denied). Kept beside the epoch, as no reset clears it: an identity
   * read naming the epoch answers the asking writer's, which its device archives `rejected` before
   * its store empties.
   */
  denials: defineTable({
    row: v.string(),
    writer: v.string(),
    field: v.string(),
    counters: v.array(v.number()),
    code: v.string(),
  })
    .index("by_row", ["row"])
    .index("by_writer", ["writer"]),

  /**
   * The reset's progress, one document beside the `stamp` it runs under (`Stamp.start`): its next
   * slice `job`, the `slice` it counted, the one that runs, and the `status` where that slice resumes: the
   * cleared table the slice before it was deleting and the creation time of the last row it
   * deleted there, or, where it `read` the log for rows no settle folded yet, the log and the row
   * it stopped at; and, `parked`, the field whose settle it waits on there, whose fold schedules the next,
   * `job` then the settle the slice scheduled (docs/spec/sync/reset.md, Folded).
   */
  slices: defineTable({
    stamp: v.id("contracts"),
    job: v.id("_scheduled_functions"),
    slice: v.number(),
    status: sliceStatusValidator(),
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
    status: v.union(
      v.object({ kind: v.literal("reserved") }),
      v.object({ kind: v.literal("bound"), storageId: v.string() }),
    ),
  })
    .index("by_identity_and_replicaid_and_localstorageid", [
      "identity",
      "replicaId",
      "localStorageId",
    ])
    .index("by_identity_and_replicaid_and_status", ["identity", "replicaId", "status.kind"])
    .index("by_storageid", ["status.storageId"]),

  /**
   * A row a replica inserted offline that a collaborative value may name: the id the replica minted
   * for it, its lineage id, which names it inside collaborative values, the root of the replica
   * whose record's run inserted it, and that record's counter.
   */
  insertions: defineTable({
    table: v.string(),
    rowId: v.string(),
    owner: v.string(),
    counter: v.number(),
    ordinal: v.number(),
    lineage: v.string(),
  }).index("by_table_and_rowid", ["table", "rowId"]),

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
  passes: defineTable({ work: workValidator() }),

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
  /** A field's control: its containers' state, and its owner chain (`chunked/`). */
  chunkHeads: defineTable({
    field: v.string(),
    table: v.string(),
    rowId: v.string(),
    name: v.string(),
    version: versionValidator(),
    /** The version the application row's entry carries: the one a fold last wrote there
     * (docs/spec/fields/merge.yaml, Versioned). */
    row: v.optional(versionValidator()),
    digest: v.string(),
    /** The first part of its containers' state (`chunked/state.ts`): the root's router, the
     * directory beside it and its head chunk, and each nested container's router and directory
     * (docs/spec/fields/kinds.yaml, Composed); the rest are `chunkBodies` parts at number 0
     * (docs/spec/fields/log.yaml, Parted). */
    state: v.bytes(),
    /** How many parts of `state` follow at number 0, absent for none. */
    parts: v.optional(v.number()),
    /** The row holds a value its kind does not take, adopted whole (docs/spec/fields/log.yaml,
     * Raw): the containers stand as the last value of its kind left them. */
    raw: v.optional(v.literal(true)),
    next: v.number(),
    writers: v.number(),
    bytes: v.number(),
    seed: v.string(),
    cursor: cursorValidator(),
    /** How many adoptions the window logged at `version` (`chunkAdoptions`), absent for none: a
     * reader reads the log only where it counts one (docs/spec/fields/log.yaml, Adopted). */
    adopted: v.optional(v.number()),
    kept: v.optional(v.number()),
  })
    .index("by_field", ["field"])
    .index("by_row", ["rowId", "field"]),
  /** docs/spec/fields/log.yaml, Follow; docs/spec/fields/merge.yaml, Floor */
  chunkFolds: defineTable({
    field: v.string(),
    counter: v.number(),
    part: v.number(),
    nonce: v.string(),
    from: versionValidator(),
    next: v.number(),
    records: v.bytes(),
    fronts: v.optional(v.bytes()),
  }).index("by_counter", ["field", "counter", "part"]),
  /** A document of a field's containers by its number, its first part without `part` and the
   * rest in order after it (docs/spec/fields/log.yaml, Parted). */
  chunkBodies: defineTable({
    field: v.string(),
    inc: v.number(),
    part: v.optional(v.number()),
    chunk: v.bytes(),
  }).index("by_inc", ["field", "inc", "part"]),
  /** The re-key map that retired incarnation `inc`, `version` the control's counter of the fold
   * that wrote it, the answers past which carry it (docs/spec/fields/log.yaml, Repointed). */
  chunkMaps: defineTable({
    field: v.string(),
    inc: v.number(),
    version: v.number(),
    map: v.bytes(),
  })
    .index("by_inc", ["field", "inc"])
    .index("by_version", ["field", "version"]),
  /** A writer's index in a field's dictionary; `rowId`, its row's hosted id, which a push reads
   * every field of a row by, as every chunk table but the containers' documents keys it
   * (docs/spec/fields/log.yaml, Behind). */
  chunkNames: defineTable({
    field: v.string(),
    rowId: v.string(),
    writer: v.string(),
    index: v.number(),
  })
    .index("by_writer", ["field", "writer"])
    .index("by_index", ["field", "index"])
    .index("by_row", ["writer", "rowId", "field"]),
  /** A call's records on a field: the log a fold reads past the control's cursor, and its
   * writer's status entry while it is the writer's first own row by `by_own`. */
  chunkRows: defineTable({
    field: v.string(),
    rowId: v.string(),
    /** The field's name in its row, which a settle walking the row's log folds it under
     * (docs/spec/fields/log.yaml, Slice). */
    name: v.string(),
    ts: v.commitTs(),
    seq: v.number(),
    writer: v.string(),
    records: v.bytes(),
    /** The last counter a narrowed fold folded of this row, the cursor's `through`. */
    through: v.optional(v.number()),
    pair: v.optional(pairValidator()),
    seed: v.optional(v.string()),
    wake: v.optional(v.string()),
    /** A hosted run's row: the table its field's row is in, which the table pass reads by. */
    hosted: v.optional(v.string()),
    /** The partition key of the principal whose device logged it, which ranks its framed
     * records (docs/spec/fields/conflicts.yaml, Keyed). */
    principal: v.optional(v.string()),
    /** The control version counter its writer's view stood on where that view adopted an outside
     * write, which orders the row after that write (docs/spec/fields/log.yaml, Adopted). */
    stood: v.optional(v.number()),
    /** How many of the window's logged adoptions that view stood on, where more than one
     * (docs/spec/fields/log.yaml, Adopted). */
    level: v.optional(v.number()),
    /** Its writer's `S` past the field's control once this row's records applied, as the call's
     * log kept it beside its newest row (docs/spec/fields/log.yaml, Applied). */
    kept: v.optional(keptValidator()),
  })
    .index("by_cursor", ["field", "ts", "seq"])
    .index("by_row", ["rowId", "ts", "seq"])
    .index("by_own", ["field", "writer", "ts", "seq"])
    .index("by_hosted", ["hosted", "field", "ts", "seq"])
    .index("by_writer_row", ["writer", "rowId", "field", "ts", "seq"]),
  chunkMarkers: defineTable({
    writer: v.string(),
    field: v.string(),
    flipped: v.array(v.object({ counter: v.number(), code: v.string() })),
  }).index("by_writer", ["writer"]),
  chunkHosted: defineTable({ field: v.string(), counter: v.number() }).index("by_field", ["field"]),
  /** An outside write's adoption as the first view that adopted it logged it, which every later
   * reader of the window and the fold reuse: the control version counter it stood on, the writer
   * and dictionary index it mints under, and the row's value it took the chunks to, one document an
   * adoption, all deleted by the fold that consumes them (docs/spec/fields/log.yaml, Adopted). */
  chunkAdoptions: defineTable({
    field: v.string(),
    rowId: v.string(),
    counter: v.number(),
    index: v.number(),
    writer: v.string(),
    digest: v.string(),
    value: v.any(),
  })
    .index("by_index", ["field", "index"])
    .index("by_row", ["rowId", "field", "index"]),

  /**
   * A device's directory row ({@link Members}): its key (64 lowercase hex), the partition key of
   * the principal it signed in as, the author index its key was assigned among the principal's
   * devices, its home relay when it has one, and the writer of the replica that wrote it, which
   * `replicas:retire` deletes it by.
   */
  directory: defineTable({
    key: v.string(),
    principal: v.string(),
    index: v.int64(),
    relay: v.optional(v.string()),
    writer: v.string(),
  })
    .index("by_key", ["key"])
    .index("by_principal", ["principal", "index"])
    .index("by_writer", ["writer"]),
  /**
   * A room record's reference ({@link Ranked}): 60 B read from the signed header its push carried,
   * which names the record, verified under the key the room's logs give its author, beside the
   * record it frames and the header's digest.
   */
  roomRecords: defineTable({
    writer: v.string(),
    counter: v.number(),
    room: v.string(),
    digest: v.string(),
    reference: v.bytes(),
  })
    .index("by_record", ["writer", "counter"])
    .index("by_digest", ["digest"]),
  /**
   * A room row's fold unit ({@link Ranked}): its plain fields (`unit` empty) or one collaborative
   * field, with its marks, one a room author of a scope whose record its render took in, its cells'
   * distinct sources and each cell's source by index; written only by the transaction that renders
   * the unit.
   * The plain unit keeps the room its row was last rendered in and the row's epoch there: the
   * reference of the arrival record whose push moved the row in, none where no arrival did.
   */
  roomUnits: defineTable({
    table: v.string(),
    rowId: v.string(),
    unit: v.string(),
    marks: v.bytes(),
    sources: v.bytes(),
    cells: v.array(v.object({ cell: v.string(), source: v.number() })),
    room: v.optional(v.string()),
    epoch: v.optional(v.bytes()),
  }).index("by_unit", ["table", "rowId", "unit"]),
  /**
   * A claim a later record of another principal made of a cell it overwrote blindly
   * ({@link SupersededLaw}): the claimed record's header digest, the cell, the claimant, and the
   * claimed record's writer and counter, by which its verdict or its replica's retirement deletes it.
   */
  superseded: defineTable({
    digest: v.string(),
    table: v.string(),
    rowId: v.string(),
    cell: v.string(),
    writer: v.string(),
    counter: v.number(),
    claimed: v.string(),
    at: v.number(),
  })
    .index("by_digest", ["digest"])
    .index("by_claimed", ["claimed", "at"]),
  /**
   * A claim that stood for none of its claimant's records yet ({@link SupersededLaw}): its claimant
   * read a claimed cell, wrote no write to this one, or was refused. It passes to the next record of
   * the claimant's writer that overwrites the cell blind, and goes as a `superseded` row does: the
   * claimed header's digest, the cell, the claimant's writer, and the claimed writer and counter.
   */
  passed: defineTable({
    digest: v.string(),
    table: v.string(),
    rowId: v.string(),
    cell: v.string(),
    writer: v.string(),
    claimed: v.string(),
    at: v.number(),
  })
    .index("by_digest", ["digest"])
    .index("by_writer", ["writer", "table", "rowId", "cell"])
    .index("by_claimed", ["claimed", "at"]),
  /**
   * A replica `replicas:retire` retired ({@link Retired}): its writer, and the key its directory
   * row named when it had one. Neither lists again, and no reset clears it.
   */
  retired: defineTable({ writer: v.string(), key: v.optional(v.string()) })
    .index("by_writer", ["writer"])
    .index("by_key", ["key"]),

  /**
   * A keyring's head ({@link Appended}): its root entry's digest, the name the root gives it (an
   * account's user, an audience's table and row), its tip's digest and length, and its `status`:
   * `staged` before its first `Key`, then `keyed` by its newest generation's id, the one its wraps
   * are held for ({@link Retained}); an audience's root names the root it `succeeds`, and is
   * `succeeded` by the root whose first `Key` lands after it ({@link Succeeded}), and a root
   * another's first `Key` outran is `reaped`. An audience's
   * `members` counts the `Root` and the `Add`s it admitted less the `Remove`s of members it held,
   * which a `Key` checks its staged wraps against ({@link Staged}). `generations` counts the
   * `Key`s the log holds, and a successor's `reappended` the length of the log it succeeds through
   * the newest entry it re-appended ({@link Reappended}). Digests and ids are lowercase hex.
   */
  keyrings: defineTable({
    root: v.string(),
    user: v.optional(v.string()),
    table: v.optional(v.string()),
    row: v.optional(v.string()),
    head: v.string(),
    length: v.number(),
    generations: v.number(),
    status: v.union(
      v.object({ kind: v.literal("staged") }),
      v.object({ kind: v.literal("keyed"), key: v.string() }),
      v.object({ kind: v.literal("succeeded"), key: v.string(), successor: v.string() }),
      v.object({ kind: v.literal("reaped") }),
    ),
    succeeds: v.optional(v.string()),
    members: v.optional(v.number()),
    reappended: v.optional(v.number()),
  })
    .index("by_root", ["root"])
    .index("by_user", ["user"])
    .index("by_row", ["row"])
    .index("by_table_and_row_and_status", ["table", "row", "status.kind"]),
  /**
   * A keyring's entries in log order, each its frozen bytes beside what the deployment read of
   * them: the member a `Root`, `Add` or `Remove` names, whether it `removed` it or seats it a
   * `sealer` ({@link Sealer}), and a `Key`'s generation id ({@link Retained}). A `Remove` staged ahead of its `Key` is `staged` under its
   * generation's id in a `run` of its staging, and is the log's only once that generation's `Key`
   * names the same `run` ({@link Staged}). `generations` counts the `Key`s the log holds through
   * the entry, so a successor's `Succeeds` is checked against any prefix in one read
   * ({@link Succeeded}).
   */
  entries: defineTable({
    keyring: v.id("keyrings"),
    at: v.number(),
    bytes: v.bytes(),
    generations: v.number(),
    member: v.optional(v.string()),
    removed: v.optional(v.literal(true)),
    sealer: v.optional(v.literal(true)),
    key: v.optional(v.string()),
    staged: v.optional(v.string()),
    run: v.optional(v.number()),
  })
    .index("by_keyring_and_at", ["keyring", "at"])
    .index("by_keyring_and_member_and_at", ["keyring", "member", "at"])
    .index("by_keyring_and_key", ["keyring", "key"])
    .index("by_keyring_and_staged_and_run", ["keyring", "staged", "run"])
    .index("by_keyring_and_removed_and_at", ["keyring", "removed", "at"]),
  /**
   * A generation one device stages on an audience before its `Key` ({@link Staged}): the device
   * and the account it signs for, how many members' wraps it filed, and whether it is still
   * `live`, `keyed` by its `Key`, `superseded` by the next, `reaped` by another's `Key`, or
   * `tainted` by the `Remove` of a member it wrapped; and its `run` of staged `Remove`s, `count`
   * of them chained from the head `base` at the length `from` to the digest `tip`, `sealers` of
   * them a sealer's, which no member count holds ({@link Sealer}).
   */
  stagings: defineTable({
    keyring: v.id("keyrings"),
    key: v.string(),
    device: v.string(),
    account: v.string(),
    staged: v.number(),
    state: stagingStateValidator(),
    run: v.number(),
    base: v.string(),
    from: v.number(),
    count: v.number(),
    sealers: v.optional(v.number()),
    tip: v.string(),
  })
    .index("by_keyring_and_key", ["keyring", "key"])
    .index("by_keyring_and_state", ["keyring", "state"]),
  /**
   * The members an account's log names, one row each, `joined` while the deployment attributed
   * the `Add` that put it there ({@link Appended}); a `Remove` keeps the row as `joined: false`,
   * which refuses its key a directory row until an `Add` seats it again (sync/peers.yaml, Admitted). An
   * audience's members are its entries' own, by member.
   */
  seats: defineTable({
    keyring: v.id("keyrings"),
    member: v.string(),
    joined: v.boolean(),
  })
    .index("by_keyring_and_member", ["keyring", "member"])
    .index("by_keyring_and_joined", ["keyring", "joined"])
    .index("by_member_and_joined", ["member", "joined"]),
  /**
   * A generation's wrap to one member, by the member's key ({@link Retained}): the newest's and
   * those staged past it, and of every generation the wraps whose recipient its `Key` `filed`, the
   * rows of its members commitment the generation before it did not cover.
   */
  wraps: defineTable({
    keyring: v.id("keyrings"),
    key: v.string(),
    ...recipientValidator().fields,
    bytes: v.bytes(),
    filed: v.optional(v.literal(true)),
  })
    .index("by_keyring_and_key_and_member", ["keyring", "key", "member"])
    .index("by_keyring_and_key_and_filed_and_member", ["keyring", "key", "filed", "member"]),
  /**
   * An audience's invite ({@link Invited}): the digest of its `Invite` entry, its place and key,
   * the token the application keeps, the escrow (the newest generation wrapped to the invite's
   * recipient) and its one join: `open`, `filed` by the account and user named, `admitted` by the
   * application's join, `joined` by its `Invited`, or `void`, a `Remove` having followed it.
   */
  invites: defineTable({
    keyring: v.id("keyrings"),
    invite: v.string(),
    at: v.number(),
    key: v.string(),
    token: v.string(),
    escrow: v.optional(v.object({ key: v.string(), bytes: v.bytes() })),
    state: v.union(
      v.literal("open"),
      v.literal("filed"),
      v.literal("admitted"),
      v.literal("joined"),
      v.literal("void"),
    ),
    account: v.optional(v.string()),
    user: v.optional(v.string()),
  })
    .index("by_token", ["token"])
    .index("by_keyring_and_invite", ["keyring", "invite"])
    .index("by_keyring_and_state", ["keyring", "state"])
    .index("by_keyring_and_user_and_state", ["keyring", "user", "state"]),
  /** A sender record: a sender key a device drew for one generation, wrapped to it and signed. */
  senders: defineTable({
    keyring: v.id("keyrings"),
    key: v.string(),
    sender: v.string(),
    bytes: v.bytes(),
  })
    .index("by_keyring_and_key_and_sender", ["keyring", "key", "sender"])
    .index("by_sender", ["sender"]),
});
