import type { Wire } from "../../../../docs/spec/sync/contracts.yaml";

/** {@link Wire} */
export const WRITE_DECLARATION = {
  roots: ["Write", "Tend", "SeatRequest", "Wrote", "Thrown", "Tended"],
  types: {
    IdPair: { fields: { minted: "id", hosted: "id" } },
    Write: {
      fields: {
        acked: "u64?",
        contract: "str",
        by: "By",
        swaps: "IdPair[]",
        push: "bytes",
        record: "Sent",
      },
    },
    Tend: {
      fields: {
        acked: "u64?",
        contract: "str",
        by: "By",
        asked: "Ask[]",
        refused: "Refusal[]",
        retired: "str[]",
      },
    },
    By: {
      tag: "kind",
      variants: {
        own: { seat: "id", guard: "str?", moved: "Moved?", replayed: "true?" },
        carried: { replica: "str", root: "str", guard: "str" },
      },
    },
    Moved: { fields: { from: "u64", succeeds: "str" } },
    Ask: { fields: { counter: "u64", seed: "str" } },
    Refusal: {
      fields: { counter: "u64", seed: "str", error: "value", claims: "RoomClaim[]" },
    },
    Sent: {
      fields: {
        held: "Held?",
        seeds: "Seed[]",
        reads: "str",
        crossed: "true?",
        sealed: "Sealed[]",
        resealed: "bytes[]",
        roots: "Appended[]",
        frames: "RoomFrame[]",
        claims: "RoomClaim[]",
      },
    },
    Seed: { fields: { field: "u32", seed: "str" } },
    Held: {
      fields: {
        writer: "str",
        members: "str[]",
        whole: "bool",
        after: "i64?",
        rows: "HeldSent[]",
      },
    },
    HeldSent: {
      fields: {
        table: "str",
        rowId: "id",
        name: "str",
        field: "str",
        counter: "u64",
        rows: "ContainerRow[]",
        argument: "str?",
        edit: "bytes?",
        pair: "Pair",
        emptied: "true?",
      },
    },
    ContainerRow: { fields: { address: "str[]", row: "bytes" } },
    Version: { fields: { counter: "f64", nonce: "str" } },
    Pair: { fields: { control: "Version?", row: "Version?", seed: "str?" } },
    Sealed: {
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
    SeatRequest: { fields: { contract: "str", replica: "str", root: "str", epoch: "i64" } },
    Keyed: {
      fields: { at: "u64", field: "str", address: "str[]", row: "bytes", more: "true?" },
    },
    Bare: { fields: { field: "str", digest: "str", own: "u64?" } },
    Remint: { fields: { address: "str[]", row: "bytes" } },
    Reminted: { fields: { field: "str", rows: "Remint[]" } },
    Wrote: {
      fields: { ids: "IdPair[]", uploads: "str[]?", bare: "Bare[]?" },
    },
    Receipt: {
      fields: {
        ids: "IdPair[]",
        uploads: "str[]?",
        at: "i64",
        error: "value?",
        keyed: "Keyed[]?",
        bare: "Bare[]?",
        reminted: "Reminted[]?",
      },
    },
    Outcome: { values: ["behind", "acked", "taken", "reclaimed", "filed"] },
    Reseal: { fields: { handle: "bytes", generation: "u32", row: "str" } },
    Thrown: {
      tag: "kind",
      variants: {
        refused: { code: "str", message: "str", data: "value?" },
        resent: { receipt: "Receipt" },
        told: { outcome: "Outcome", readyThrough: "f64" },
        clock: { clock: "f64" },
        reseal: { reseal: "Reseal[]" },
        unbound: {},
      },
    },
    Answered: {
      tag: "kind",
      variants: {
        receipt: { counter: "u64", receipt: "Receipt" },
        told: { counter: "u64", outcome: "Outcome", readyThrough: "f64" },
      },
    },
    Tended: { fields: { answers: "Answered[]", readyThrough: "f64", reseal: "Reseal[]?" } },
  },
} as const;
