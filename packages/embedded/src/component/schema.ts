import { defineSchema, defineTable } from "convex/server";
import { v } from "convex/values";

import { handlesValidator } from "./handles";
import { workValidator } from "./pass";
import { admittedValidator, receiptValidator } from "./sequenced/answers";
import { containerValidator, entryValidator } from "./sequenced/tree";
import { keptValidator } from "./chunked/applied";
import { cursorValidator, pairValidator, versionValidator } from "./chunked/version";
import { revisionFields } from "../contract/revision";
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
  Hold,
  Keyed,
  Listed,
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
  Signed,
  Superseded as SupersededLaw,
  Verified,
  Housed,
} from "../../../../docs/spec/sync/peers.yaml";
import type { Sealed } from "../../../../docs/spec/sync/reclaim.yaml";
import type { Published, Requested } from "../../../../docs/spec/sync/seal.yaml";
import type { Validated } from "../../../../docs/spec/sync/reset.md";
import { recipientValidator } from "./keyring";
import { stagingStateValidator } from "./staged";
import { contractStatusValidator, sliceStatusValidator } from "./stamped";

/** {@link Protocol}, {@link Cursor}, {@link Root}, {@link Paged}, {@link Keyed}, {@link Listed}, {@link Whole}, {@link Rendered}, {@link Shown}, {@link Unwritten}, {@link Control}, {@link Hold}, {@link Counter}, {@link Clock}, {@link Bound}, {@link Resend}, {@link Carried}, {@link Appended}, {@link Invited}, {@link Reappended}, {@link Retained}, {@link Sealer}, {@link Staged}, {@link Succeeded}, {@link Members}, {@link Moved}, {@link Housed}, {@link Verified}, {@link SupersededLaw}, {@link Signed}, {@link Retired}, {@link Sealed}, {@link Validated}, {@link Published}, {@link Requested} */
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
    /** {@link Housed} */
    room: v.optional(v.bytes()),
  })
    .index("by_cursor", ["field", "ts", "seq"])
    .index("by_row", ["table", "rowId", "ts", "seq"])
    .index("by_dot", ["field", "writer", "counter"])
    .index("by_rendered", ["field", "verdict", "ts", "seq"])
    .index("by_flagged", ["field", "verdict", "writer", "counter"]),
  /** docs/spec/sync/reset.md, Ids; docs/spec/fields/log.yaml, Collected */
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
  /** docs/spec/fields/log.yaml, Control */
  rowControls: defineTable({
    table: v.string(),
    rowId: v.string(),
    term: v.number(),
    /** docs/spec/fields/log.yaml, Wedged */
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
    kept: v.array(v.object({ mark: v.id("fieldSeeded"), rows: v.number() })),
  }).index("by_slot", ["field", "slot", "ts", "seq"]),

  /** {@link Bound}; docs/spec/sync/drift.yaml, Diverged */
  ancestry: defineTable({
    root: v.string(),
    writer: v.bytes(),
    hex: v.string(),
    prior: v.optional(v.bytes()),
    /** docs/spec/sync/auth/partitions.yaml, Partition */
    identity: v.optional(v.string()),
    /** docs/spec/sync/peers.yaml, Moved */
    from: v.optional(v.number()),
    /** docs/spec/sync/peers.yaml, Moved */
    succeeds: v.optional(v.bytes()),
  })
    .index("by_root", ["root"])
    .index("by_hex", ["hex"])
    .index("by_succeeds", ["succeeds"]),
  /** docs/spec/sync/drift.yaml, Diverged */
  admissions: defineTable(
    admittedValidator().extend({
      /** docs/spec/fields/ids.yaml, Prefix */
      prefix: v.optional(v.string()),
      /** docs/spec/mutations/admission.yaml, Retired */
      collection: v.union(v.literal("idle"), v.literal("started")),
      /** docs/spec/fields/ids.yaml, Deployed */
      deployed: v.optional(v.number()),
      /** docs/spec/fields/log.yaml, Snapshot */
      logged: v.optional(v.number()),
      /** docs/spec/mutations/admission.yaml, Slot */
      slot: v.optional(v.array(receiptValidator())),
      /** docs/spec/sync/peers.yaml, Verified */
      signer: v.optional(
        v.object({
          room: v.string(),
          anchor: v.number(),
          log: v.string(),
          account: v.number(),
          device: v.number(),
          key: v.bytes(),
          era: v.object({ successions: v.number(), removals: v.number() }),
        }),
      ),
    }),
  )
    .index("by_writer", ["writer"])
    /** docs/spec/sync/drift.yaml, Diverged */
    .index("by_writer_and_ready", ["writer", "readyThrough"])
    /** docs/spec/mutations/admission.yaml, Amended */
    .index("by_ended_and_writer", ["ended", "writer"])
    /** docs/spec/mutations/admission.yaml, Amended */
    .index("by_writer_and_amended", ["writer", "retiredAmends.counter"])
    /** docs/spec/fields/ids.yaml, Prefix */
    .index("by_root_and_prefix", ["root", "prefix"]),
  /** {@link Resend}, docs/spec/mutations/admission.yaml, Retired */
  receipts: defineTable(
    v.union(
      v.object({
        writer: v.string(),
        from: v.number(),
        through: v.number(),
        entries: v.array(receiptValidator()),
        parts: v.optional(v.number()),
      }),
      /** docs/spec/storage/outbox.md, Twice */
      v.object({
        writer: v.string(),
        ready: v.number(),
        forwarded: v.string(),
        part: v.number(),
        text: v.string(),
      }),
    ),
  )
    .index("by_writer_and_through_and_from", ["writer", "through", "from"])
    .index("by_writer_and_ready", ["writer", "ready"])
    .index("by_writer_and_forwarded_and_part", ["writer", "forwarded", "part"]),
  /** docs/spec/mutations/admission.yaml, Amended */
  amends: defineTable(
    v.union(
      v.object({
        writer: v.string(),
        counter: v.number(),
        kind: v.literal("flipped"),
        code: v.string(),
      }),
      v.object({
        writer: v.string(),
        counter: v.number(),
        kind: v.literal("refused"),
        field: v.string(),
      }),
    ),
  ).index("by_writer_and_counter", ["writer", "counter"]),
  /** docs/spec/sync/reset.md, Stamp, Epoch */
  contracts: defineTable({
    wire: v.string(),
    status: contractStatusValidator(),
    /** docs/spec/sync/reset.md, Minted, Folded */
    handles: v.optional(handlesValidator()),
    /** docs/spec/sync/pages.yaml, Sealed; docs/spec/sync/drift.yaml, Rotated */
    secret: v.optional(v.bytes()),
  }),

  /** docs/spec/sync/reset.md, Ids */
  minted: defineTable({ index: v.number() }),

  /** docs/spec/sync/reset.md, Denied */
  denials: defineTable({
    row: v.string(),
    writer: v.string(),
    field: v.string(),
    counters: v.array(v.number()),
    code: v.string(),
  })
    .index("by_row", ["row"])
    .index("by_writer", ["writer"]),

  /** docs/spec/sync/reset.md, Folded, Slices, Job */
  slices: defineTable({
    stamp: v.id("contracts"),
    job: v.id("_scheduled_functions"),
    slice: v.number(),
    status: sliceStatusValidator(),
  }),

  /** docs/spec/files/upload.yaml, Reserve, docs/spec/files/upload.yaml, One */
  uploads: defineTable({
    identity: v.string().optional(),
    replicaId: v.string(),
    localStorageId: v.string(),
    sha256: v.string(),
    size: v.number(),
    /** docs/spec/fields/sealed.yaml, Stated */
    sealed: v.boolean(),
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
    .index("by_replicaid_and_status", ["replicaId", "status.kind"])
    .index("by_storageid", ["status.storageId"]),

  /** docs/spec/fields/lineage.yaml, Filed */
  insertions: defineTable({
    table: v.string(),
    rowId: v.string(),
    owner: v.string(),
    counter: v.number(),
    ordinal: v.number(),
    lineage: v.string(),
  }).index("by_table_and_rowid", ["table", "rowId"]),

  /** docs/spec/fields/lineage.yaml, Filed */
  mints: defineTable({
    table: v.string(),
    prefix: v.string(),
    last: v.number(),
    ids: v.array(v.string()),
  }).index("by_table_and_prefix_and_last", ["table", "prefix", "last"]),

  passes: defineTable({ work: workValidator() }),

  /** docs/spec/mutations/revisions.yaml, Validators, Called, Refused */
  revisions: defineTable(
    v.union(
      v.object({
        ...revisionFields,
        subject: v.literal("row"),
        table: v.string(),
        rowId: v.string(),
        value: v.bytes().optional(),
        deleted: v.boolean(),
        /** docs/spec/mutations/revisions.yaml, Scope */
        scope: v.string().optional(),
        /** docs/spec/mutations/revisions.yaml, Refused */
        place: v.string().optional(),
      }),
      v.object({
        ...revisionFields,
        subject: v.literal("call"),
        path: v.string(),
        /** docs/spec/mutations/revisions.yaml, Refused */
        place: v.string().optional(),
      }),
      /** docs/spec/mutations/revisions.yaml, Refused */
      v.object({
        revId: v.string(),
        origin: v.literal("unseen"),
        subject: v.literal("notice"),
        place: v.string(),
        refused: v.string(),
        createdAt: v.number(),
      }),
    ),
  )
    .index("by_revid", ["revId"])
    .index("by_mutationid", ["mutationId"])
    .index("by_origin_and_createdat_and_revid", ["origin", "createdAt", "revId"])
    .index("by_origin_and_place_and_createdat_and_revid", ["origin", "place", "createdAt", "revId"])
    .index("by_table_and_rowid_and_revid", ["table", "rowId", "revId"])
    .index("by_table_and_rowid_and_status", ["table", "rowId", "status"])
    .index("by_table_and_rowid_and_createdat_and_revid", ["table", "rowId", "createdAt", "revId"])
    .index("by_table_and_scope_and_createdat_and_revid", ["table", "scope", "createdAt", "revId"]),
  /** docs/spec/fields/log.yaml, Control */
  chunkHeads: defineTable({
    field: v.string(),
    table: v.string(),
    rowId: v.string(),
    name: v.string(),
    version: versionValidator(),
    /** docs/spec/fields/merge.yaml, Versioned */
    row: v.optional(versionValidator()),
    digest: v.string(),
    /** docs/spec/fields/log.yaml, Parted; docs/spec/fields/kinds.yaml, Composed */
    state: v.bytes(),
    /** docs/spec/storage/component/trees.md, Paged */
    parts: v.optional(v.number()),
    /** docs/spec/fields/log.yaml, Raw */
    raw: v.optional(v.literal(true)),
    next: v.number(),
    writers: v.number(),
    bytes: v.number(),
    /** docs/spec/fields/merge.yaml, Floor */
    weight: v.number(),
    seed: v.string(),
    cursor: cursorValidator(),
    /** docs/spec/fields/log.yaml, Reseeded */
    seeded: v.optional(versionValidator()),
    /** docs/spec/fields/merge.yaml, Assigned */
    adopted: v.optional(v.number()),
    /** docs/spec/fields/merge.yaml, Floor */
    kept: v.optional(v.object({ weight: v.number(), oldest: v.number() })),
    /** docs/spec/fields/merge.yaml, Floor */
    mapped: v.optional(
      v.object({
        weight: v.number(),
        least: v.optional(v.number()),
        collected: v.optional(v.number()),
      }),
    ),
    /** docs/spec/fields/feeds.yaml, Renewed */
    at: v.optional(v.commitTs()),
  })
    .index("by_field", ["field"])
    .index("by_row", ["rowId", "field"]),
  /** docs/spec/fields/log.yaml, Follow; docs/spec/fields/merge.yaml, Floor */
  chunkFolds: defineTable({
    field: v.string(),
    counter: v.number(),
    nonce: v.string(),
    from: versionValidator(),
    /** docs/spec/mutations/revisions.yaml, Patch */
    digest: v.string(),
    next: v.number(),
    records: v.bytes(),
    /** docs/spec/fields/log.yaml, Follow */
    entries: v.bytes(),
  }).index("by_counter", ["field", "counter"]),
  /** docs/spec/fields/log.yaml, Parted */
  chunkBodies: defineTable({
    field: v.string(),
    /** docs/spec/fields/kinds.yaml, Composed */
    address: v.optional(v.array(v.string())),
    inc: v.number(),
    part: v.optional(v.number()),
    chunk: v.bytes(),
  }).index("by_inc", ["field", "address", "inc", "part"]),
  /** docs/spec/fields/log.yaml, Repointed */
  chunkMaps: defineTable({
    field: v.string(),
    /** docs/spec/fields/kinds.yaml, Composed */
    address: v.optional(v.array(v.string())),
    inc: v.number(),
    version: v.number(),
    map: v.bytes(),
  })
    .index("by_inc", ["field", "address", "inc"])
    .index("by_version", ["field", "version"]),
  /** docs/spec/fields/log.yaml, Hold */
  chunkNames: defineTable({
    field: v.string(),
    rowId: v.string(),
    writer: v.string(),
    index: v.number(),
    /** docs/spec/sync/peers.yaml, Placed */
    folded: v.optional(v.number()),
  })
    .index("by_writer", ["field", "writer"])
    .index("by_index", ["field", "index"])
    .index("by_row", ["writer", "rowId", "field"]),
  /** docs/spec/fields/log.yaml, Control */
  chunkRows: defineTable({
    field: v.string(),
    rowId: v.string(),
    /** docs/spec/fields/log.yaml, Slice */
    name: v.string(),
    ts: v.commitTs(),
    seq: v.number(),
    writer: v.string(),
    records: v.bytes(),
    /** docs/spec/fields/log.yaml, Control */
    through: v.optional(v.number()),
    pair: v.optional(pairValidator()),
    seed: v.optional(v.string()),
    wake: v.optional(v.string()),
    /** docs/spec/fields/hosted.yaml, Write */
    hosted: v.optional(v.string()),
    /** docs/spec/fields/conflicts.yaml, Framed */
    principal: v.optional(v.string()),
    /** docs/spec/fields/log.yaml, Hold */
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
  /** {@link Members} */
  directory: defineTable({
    key: v.string(),
    principal: v.string(),
    index: v.int64(),
    relay: v.optional(v.string()),
    writer: v.string(),
    changed: v.int64(),
  })
    .index("by_key", ["key"])
    .index("by_principal", ["principal", "index"])
    .index("by_changed", ["principal", "changed"])
    .index("by_writer", ["writer"]),
  /** {@link Members} */
  directoryGone: defineTable({
    key: v.string(),
    principal: v.string(),
    changed: v.int64(),
  })
    .index("by_principal_and_key", ["principal", "key"])
    .index("by_changed", ["principal", "changed"]),
  /** {@link Published}, {@link Requested} */
  published: defineTable({
    key: v.string(),
    principal: v.string(),
    name: v.string(),
    public: v.bytes(),
  })
    .index("by_key", ["key"])
    .index("by_principal_and_name", ["principal", "name"]),
  /** {@link Verified} */
  roomRecords: defineTable({
    writer: v.string(),
    counter: v.number(),
    room: v.string(),
    digest: v.string(),
    reference: v.bytes(),
  })
    .index("by_record", ["writer", "counter"])
    .index("by_digest", ["digest"]),
  /** {@link SupersededLaw} */
  claims: defineTable(
    v.union(
      v.object({
        state: v.literal("superseded"),
        digest: v.string(),
        table: v.string(),
        rowId: v.string(),
        cell: v.string(),
        writer: v.string(),
        counter: v.number(),
        claimed: v.string(),
        at: v.number(),
      }),
      v.object({
        state: v.literal("passed"),
        digest: v.string(),
        table: v.string(),
        rowId: v.string(),
        cell: v.string(),
        writer: v.string(),
        claimed: v.string(),
        at: v.number(),
      }),
    ),
  )
    .index("by_digest_and_cell_and_state", ["digest", "table", "rowId", "cell", "state"])
    .index("by_state_and_writer", ["state", "writer", "table", "rowId", "cell"])
    .index("by_claimed", ["claimed", "at"]),
  /** docs/spec/sync/pages.yaml, Unreturned */
  asks: defineTable({
    slot: v.string(),
    root: v.string(),
    identity: v.string(),
    digest: v.string(),
  })
    .index("by_slot", ["slot"])
    .index("by_root_and_slot", ["root", "slot"]),
  /** docs/spec/sync/pages.yaml, Unreturned */
  heirs: defineTable({
    writer: v.string(),
    root: v.string(),
    identity: v.optional(v.string()),
  }).index("by_writer", ["writer"]),
  /** docs/spec/mutations/admission.yaml, Retired */
  retired: defineTable({ writer: v.string(), key: v.optional(v.string()) })
    .index("by_writer", ["writer"])
    .index("by_key", ["key"]),

  /** docs/spec/sync/keys.yaml, Headed */
  keyrings: defineTable({
    root: v.string(),
    user: v.optional(v.string()),
    table: v.optional(v.string()),
    row: v.optional(v.string()),
    head: v.string(),
    length: v.number(),
    generations: v.number(),
    /** docs/spec/sync/peers.yaml, Eras */
    removals: v.number(),
    status: v.union(
      v.object({ kind: v.literal("staged") }),
      v.object({ kind: v.literal("keyless") }),
      v.object({ kind: v.literal("keyed"), key: v.string() }),
      v.object({ kind: v.literal("succeeded"), key: v.string(), successor: v.string() }),
      v.object({ kind: v.literal("reaped") }),
    ),
    succeeds: v.optional(v.string()),
    members: v.optional(v.number()),
    reappended: v.optional(v.number()),
    /** docs/spec/sync/keys.yaml, Hosted */
    hosted: v.optional(v.string()),
  })
    .index("by_root", ["root"])
    .index("by_row", ["row"])
    .index("by_table_and_row_and_status", ["table", "row", "status.kind"]),
  /** docs/spec/sync/keys.yaml, Headed */
  accounts: defineTable({ user: v.string(), root: v.string(), keyring: v.id("keyrings") })
    .index("by_user", ["user"])
    .index("by_keyring", ["keyring"]),
  /** {@link Sealer}, {@link Retained}, {@link Staged}, {@link Succeeded} */
  entries: defineTable({
    keyring: v.id("keyrings"),
    at: v.number(),
    bytes: v.bytes(),
    generations: v.number(),
    /** docs/spec/sync/peers.yaml, Eras */
    removals: v.number(),
    member: v.optional(v.string()),
    removed: v.optional(v.literal(true)),
    sealer: v.optional(v.literal(true)),
    key: v.optional(v.string()),
    staged: v.optional(v.string()),
    run: v.optional(v.number()),
    /** docs/spec/sync/keys.yaml, Staged */
    after: v.optional(v.object({ staged: v.string(), run: v.number() })),
    /** docs/spec/sync/keys.yaml, Paged */
    joined: v.optional(v.literal(true)),
  })
    .index("by_keyring_and_at", ["keyring", "at"])
    .index("by_keyring_and_member_and_staged_and_at", ["keyring", "member", "staged", "at"])
    .index("by_keyring_and_member_and_joined_and_at", ["keyring", "member", "joined", "at"])
    .index("by_keyring_and_key", ["keyring", "key"])
    .index("by_keyring_and_staged_and_run", ["keyring", "staged", "run", "at"])
    .index("by_keyring_and_staged_and_at", ["keyring", "staged", "at"])
    .index("by_keyring_and_removed_and_at", ["keyring", "removed", "at"]),
  /** docs/spec/sync/keys.yaml, Paged, Staged */
  standings: defineTable({
    keyring: v.id("keyrings"),
    member: v.string(),
    appended: v.union(
      v.object({ at: v.number(), seat: v.union(v.literal("member"), v.literal("sealer")) }),
      v.object({ at: v.number(), seat: v.literal("removed"), seated: v.optional(v.number()) }),
    ),
    pending: v.optional(
      v.object({
        from: v.number(),
        runs: v.array(v.object({ key: v.string(), run: v.number(), at: v.number() })),
      }),
    ),
  }).index("by_keyring_and_member", ["keyring", "member"]),
  /** {@link Staged}, {@link Sealer} */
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
    .index("by_keyring_and_state_and_device", ["keyring", "state", "device"]),
  /** {@link Appended}; docs/spec/sync/peers.yaml, Admitted */
  seats: defineTable({
    keyring: v.id("keyrings"),
    member: v.string(),
    joined: v.boolean(),
  })
    .index("by_keyring_and_member", ["keyring", "member"])
    .index("by_keyring_and_joined", ["keyring", "joined"])
    .index("by_member_and_joined", ["member", "joined"]),
  /** {@link Retained} */
  wraps: defineTable({
    keyring: v.id("keyrings"),
    key: v.string(),
    ...recipientValidator().fields,
    bytes: v.bytes(),
    filed: v.optional(v.literal(true)),
    /** {@link Staged} */
    generations: v.number(),
  })
    .index("by_keyring_and_member_and_generations", ["keyring", "member", "generations"])
    .index("by_keyring_and_key_and_member", ["keyring", "key", "member"])
    .index("by_keyring_and_key_and_filed_and_member", ["keyring", "key", "filed", "member"]),
  /** {@link Invited} */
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
  /** docs/spec/sync/keys.yaml, Sender */
  senders: defineTable({
    keyring: v.id("keyrings"),
    key: v.string(),
    sender: v.string(),
    bytes: v.bytes(),
  })
    .index("by_keyring_and_key_and_sender", ["keyring", "key", "sender"])
    .index("by_sender", ["sender"]),
});
