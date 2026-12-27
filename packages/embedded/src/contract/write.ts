import type { Wire } from "../../../../docs/spec/sync/contracts.yaml";
import { EMBEDDED_ERROR_CODES } from "./codes.ts";

const CARRIED = {
  seed: "str",
  counter: "u64",
  clock: "u64",
  minted: "u32?",
  time: "f64",
  idPaths: "str[]?",
  // docs/spec/sync/push.yaml, Sent
  inserts: "str?",
  schedules: "u32?",
  checkpoints: "Checkpoint[]?",
  reads: "str?",
  frames: "RoomFrame[]?",
  claims: "RoomClaim[]?",
  sealed: "SealedImage[]?",
  roots: "Appended[]?",
  crossed: "true?",
  resealed: "bytes[]?",
} as const;

const WRITTEN = {
  ...CARRIED,
  uploads: "u32?",
  files: "StoredFile[]?",
  held: "HeldField[][]?",
  // docs/spec/sync/keys.yaml, Told
  declined: "true?",
} as const;

const RECEIPT = {
  ids: "str|null[][]?",
  schedules: "Scheduled[]?",
  uploads: "Uploaded[]?",
  revisions: "Revised[]?",
  stamp: "f64?",
  reminted: "Reminted[]?",
  // docs/spec/mutations/revisions.yaml, Unwritten
  gone: "Gone[]?",
} as const;

/** {@link Wire} */
export const WRITE_DECLARATION = {
  roots: [
    "Write",
    "Ask",
    "Wrote",
    "Thrown",
    "Asked",
    "Stated",
    "Push",
    "WriteRecord",
    "CarriedRecord",
    "HeldField",
    "Refusal",
    "Receipt",
    "Landed",
    "AskedAnswer",
  ],
  types: {
    Write: { fields: { contract: "str", epoch: "str?", push: "Push" } },
    Stated: {
      tag: "kind",
      variants: {
        partition: { partition: "str", replica: "str", root: "str?" },
        // docs/spec/files/storage.yaml, Replayed
        seat: { seat: "id", acked: "u64", replica: "str" },
      },
    },
    // docs/spec/mutations/admission.yaml, Carried
    Push: {
      tag: "kind",
      variants: {
        own: {
          standing: "Stated",
          moved: "Moved?",
          retired: "str[]?",
          held: "HeldCall?",
          replayed: "true?",
          record: "WriteRecord",
        },
        carried: { partition: "str", replica: "str", root: "str?", record: "CarriedRecord" },
      },
    },
    Moved: { fields: { from: "u64", succeeds: "str" } },
    WriteRecord: { fields: WRITTEN },
    CarriedRecord: { fields: CARRIED },
    HeldCall: { fields: { writer: "str", members: "str[]", whole: "bool", after: "i64?" } },
    HeldField: {
      fields: {
        table: "str",
        rowId: "id",
        name: "str",
        field: "str",
        counter: "u64",
        rows: "ContainerRow[][]",
        argument: "str?",
        edit: "bytes?",
        pair: "Pair",
        emptied: "true?",
      },
    },
    ContainerRow: { fields: { address: "str[]", row: "bytes" } },
    Version: { fields: { counter: "f64", nonce: "str" } },
    Pair: { fields: { control: "Version?", row: "Version?", seed: "str?" } },
    Call: { fields: { function: "str", index: "u32" } },
    StoredFile: { fields: { ordinal: "u32", storageId: "str", frame: "Call[]" } },
    Checkpoint: {
      tag: "operation",
      variants: {
        create: { ordinal: "u32", frame: "Call[]", table: "str", rowId: "id", insert: "u32?" },
        retain: { ordinal: "u32", frame: "Call[]", table: "str", rowId: "id", insert: "u32?" },
        restore: {
          ordinal: "u32",
          frame: "Call[]",
          table: "str",
          rowId: "id",
          revision: "RevisionRow",
        },
      },
    },
    RevisionOrigin: { values: ["rejected", "replaced", "savepoint", "displaced", "delete"] },
    RevisionStatus: { values: ["active", "retained"] },
    RevisionCode: { values: Object.keys(EMBEDDED_ERROR_CODES) },
    RevisionSubject: { values: ["row"] },
    RevisionCall: { fields: { path: "str", args: "value" } },
    RevisionRow: {
      fields: {
        revId: "str",
        mutationId: "str",
        origin: "RevisionOrigin",
        status: "RevisionStatus",
        parentRevId: "str?",
        createdAt: "f64",
        code: "RevisionCode?",
        data: "value?",
        subject: "RevisionSubject",
        table: "str",
        rowId: "str",
        deleted: "bool",
        scope: "str?",
        value: "value?",
        clears: "str[]?",
        call: "RevisionCall?",
      },
    },
    SealedImage: {
      fields: { table: "str", rowId: "id", field: "str", reads: "bytes[]", envelope: "bytes" },
    },
    RoomFrame: { fields: { room: "str", header: "bytes", signature: "bytes" } },
    RoomClaim: { fields: { writer: "str", counter: "u64", frame: "RoomFrame", cells: "Cell[]" } },
    Cell: { fields: { table: "str", rowId: "id", cell: "str" } },
    Recipient: { values: ["device", "link", "recovery", "account"] },
    Wrap: {
      fields: {
        key: "str",
        kind: "Recipient",
        member: "str",
        recipient: "bytes",
        bytes: "bytes",
        filed: "true?",
      },
    },
    Sender: { fields: { key: "str", sender: "str", bytes: "bytes" } },
    Stage: { fields: { key: "str", device: "str", entries: "bytes[]" } },
    Sealing: { fields: { key: "str", bytes: "bytes" } },
    Invite: { fields: { token: "str", escrow: "Sealing?" } },
    Escrow: { fields: { invite: "str", key: "str", bytes: "bytes" } },
    Appended: {
      fields: {
        root: "str?",
        replaces: "str?",
        entries: "bytes[]",
        wraps: "Wrap[]",
        senders: "Sender[]",
        stage: "Stage?",
        invite: "Invite?",
        escrows: "Escrow[]?",
      },
    },
    // docs/spec/mutations/admission.yaml, Asked
    Ask: {
      fields: {
        contract: "str",
        epoch: "str?",
        standing: "Stated",
        asked: "Counted[]",
        retired: "str[]?",
        held: "HeldCall?",
        refused: "Unspent[]?",
        // docs/spec/sync/keys.yaml, Borne
        roots: "Appended[]?",
        // docs/spec/mutations/admission.yaml, Resend, Gap
        replayed: "true?",
      },
    },
    Counted: { fields: { counter: "u64", seed: "str" } },
    Unspent: {
      fields: { counter: "u64", seed: "str", error: "Refusal", claims: "RoomClaim[]?" },
    },
    Code: { values: ["EMBEDDED_REJECTED", "EMBEDDED_INADMISSIBLE"] },
    Crossed: { values: ["limitExceeded"] },
    Refusal: { fields: { code: "Code", refusal: "Crossed?", reason: "str?", data: "value?" } },
    Scheduled: { fields: { ordinal: "u32", id: "str" } },
    Uploaded: { fields: { ordinal: "u32", url: "str" } },
    Revised: { fields: { ordinal: "u32", revId: "str" } },
    Remint: { fields: { address: "str[]", row: "bytes" } },
    Reminted: { fields: { field: "str", rows: "Remint[][]" } },
    Receipt: { fields: RECEIPT },
    // docs/spec/mutations/admission.yaml, Resend
    Filed: {
      tag: "kind",
      variants: { applied: { receipt: "Receipt" }, refused: { error: "Refusal" } },
    },
    Landed: { fields: { field: "str", chunks: "Chunks" } },
    Chunks: {
      tag: "kind",
      variants: {
        unstarted: { row: "LandedRow", own: "f64?", value: "value?" },
        started: {
          control: "Version",
          seed: "str",
          seeded: "Version?",
          floor: "f64?",
          row: "LandedRow",
          router: "bytes",
          directory: "bytes?",
          nested: "Nested[]",
          chunks: "Chunk[]",
          maps: "bytes[]",
          retired: "f64?",
          own: "f64?",
          folded: "f64?",
          members: "Member[]?",
          raw: "value?",
        },
      },
    },
    LandedRow: { fields: { version: "Version?", digest: "str" } },
    Chunk: { fields: { inc: "f64", chunk: "bytes" } },
    Nested: {
      fields: {
        address: "str[]",
        router: "bytes",
        directory: "bytes?",
        docs: "Chunk[]?",
        maps: "bytes[]?",
      },
    },
    Next: { fields: { writer: "str", from: "f64", ready: "f64?", index: "f64?" } },
    Member: {
      fields: {
        writer: "str",
        ready: "f64?",
        index: "f64?",
        next: "Next?",
        sealed: "true?",
        folded: "f64?",
      },
    },
    Wrote: {
      fields: {
        ...RECEIPT,
        readyThrough: "f64?",
        seat: "id?",
        chunks: "Landed[][]?",
      },
    },
    Reseal: { fields: { handle: "bytes", generation: "u32", row: "str" } },
    // docs/spec/sync/keys.yaml, Told
    Removal: { fields: { members: "str", member: "str", row: "str", user: "str" } },
    // docs/spec/mutations/revisions.yaml, Unwritten
    Gone: { fields: { table: "str", rowId: "id" } },
    Thrown: {
      tag: "kind",
      variants: {
        refused: { error: "Refusal", readyThrough: "f64" },
        resent: { at: "i64", receipt: "Filed", readyThrough: "f64" },
        filed: { readyThrough: "f64" },
        acked: { readyThrough: "f64" },
        behind: { readyThrough: "f64" },
        clock: { clock: "f64", readyThrough: "f64" },
        taken: { readyThrough: "f64" },
        reclaimed: { readyThrough: "f64" },
        reseal: { reseal: "Reseal[][]", readyThrough: "f64" },
        rekey: { removals: "Removal[]?" },
        moved: {},
        unbound: {},
      },
    },
    // docs/spec/mutations/admission.yaml, Asked
    Asked: {
      fields: {
        answers: "AskedAnswer[]",
        sealed: "str[]?",
        seat: "id?",
        unbound: "true?",
        chunks: "Landed[][]?",
      },
    },
    AskedAnswer: {
      tag: "kind",
      variants: {
        resent: { at: "i64", receipt: "Filed", readyThrough: "f64" },
        acked: { readyThrough: "f64" },
        behind: { readyThrough: "f64" },
        taken: { readyThrough: "f64" },
        reclaimed: { readyThrough: "f64" },
      },
    },
  },
} as const;
