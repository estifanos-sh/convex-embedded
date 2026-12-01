import type { Framed } from "../../../../docs/spec/mutations/nested.yaml";
import type { Peered } from "../../../../docs/spec/sync/reclaim.yaml";
import type { Named } from "../../../../docs/spec/mutations/revisions.yaml";
import type { Effects, Stamp } from "../../../../docs/spec/sync/peers.yaml";

/**
 * A local mutation as its device queues it for its push: everything the replay sends, and nothing
 * the store can derive. `tools/generate.ts` generates the types and binary codecs
 * from it (`crates/storage/src/types/push.rs` among them) and folds it into the
 * `storage` and `host` identities. The push endpoint's JSON is built from it only as the request is
 * sent.
 *
 * An insert's, schedule's, upload's and revision checkpoint's ordinal is its place in its list, and
 * each names the record's own mutation. `files` names, by the id the device minted, each file its
 * run stored and kept, which the device uploads before the record and the replay's `store` answers:
 * its ordinal counts every file the run stored, and its `frame`, like a checkpoint's, names the
 * nested call that made it ({@link Framed}).
 * A `create` or `retain` checkpoint names the revision by the content address its device gave it,
 * which the replay keeps. `counter`, `clock`, `minted` and `fields` are the record's rows, authored
 * in the commit that queues the push. A field row names the declared argument its write took as
 * the field's whole value, and once a row of another writer that its frontier names leaves the
 * device's fold unanswered as written, its frontier is lowered below that writer's held rows and
 * `expected` holds the argument as that view renders it (docs/spec/fields/log.yaml, Lowered).
 * `held` names, by its record counter in the held store, each
 * field of a kind the held store holds that the write wrote: the row its call sends is minted at
 * send, so the record carries no keys. An image's `collaborative` names the fields the write wrote,
 * and holds none of their values: the field log renders a refused write's after-image at its row
 * ({@link Named}), so a write's envelope costs what it changed, never the field.
 *
 * As the store holds a push, an image's `value` is what its write left in each field that differs
 * from the row's queued base, and `unset` names, by the image's place in `afterImages`, each field
 * the base holds that the write left absent. The base is the row's image in the first push the
 * queue held for it since the queue was last empty, kept once beside the queue until it empties
 * (`crates/storage/src/store/origin.rs`), so a queued keystroke costs what it changed, never the
 * row. An image of a row the push inserts is whole and stands on no base. Its `runtime` is held once beside the queue, among the partition's queued runtimes, which
 * `runtimeAt` names by its place, and its strings are empty. Its `mutationId` is empty, the key
 * the store holds it under naming it, and so is its `logicalFingerprint`, the hash of the push
 * whole but for its images and `runtimeAt`. Every read of a push rebuilds each image whole
 * against its base, names its runtime's strings and its mutation id again and hashes its
 * fingerprint, and `unset` is empty.
 *
 * A `Frame` is what a session shares of the record instead of the call ({@link Effects}): the
 * queuing commit writes it beside the push while a session is open, with the same rows and its
 * images masked to the fields the run set, `unset` naming by place those it removed. `author` is
 * the member's index in its session, `draw` the writer its store drew it under, counted in draw
 * order, `counter` one past `push`, its record's counter under that writer ({@link Stamp}),
 * `stamp` is 0 until the commit that marks it sent assigns it
 * ({@link Stamp}), and `needs` names, by author, draw and counter, the record that inserted each
 * row the run read that a session placed. A held write names its row by the place of the image that
 * writes it, which every row a held write touches has, so the frame names each row once.
 * `writer` names the writer its held writes push under, and `succeeds`, on that writer's first
 * record (`push` 0), the writer it succeeded at its store's open, signed with the frame
 * ({@link Peered}).
 */
export const PUSH_DECLARATION = {
  root: "Push",
  types: {
    Runtime: { fields: { schemaHash: "str", moduleGraphHash: "str", contractId: "str" } },
    Insert: { fields: { table: "str", localId: "id" } },
    FieldRow: {
      fields: {
        table: "str",
        rowId: "id",
        field: "str",
        row: "bytes",
        digest: "str",
        argument: "str?",
        expected: "value?",
      },
    },
    HeldRow: {
      fields: {
        table: "str",
        rowId: "id",
        name: "str",
        field: "str",
        counter: "i64",
        argument: "str?",
      },
    },
    Image: {
      tag: "content",
      variants: {
        value: {
          table: "str",
          rowId: "id",
          value: "value",
          collaborative: "str[]",
          creationTime: "f64",
        },
        deleted: { table: "str", rowId: "id" },
      },
    },
    Unset: { fields: { image: "u32", fields: "str[]" } },
    Call: { fields: { function: "str", index: "u32" } },
    File: { fields: { ordinal: "u32", storageId: "str", frame: "Call[]" } },
    Checkpoint: {
      fields: {
        frame: "Call[]",
        operation: "str",
        table: "str",
        rowId: "id",
        revId: "str?",
        revision: "value?",
      },
    },
    Need: { fields: { author: "u32", draw: "u64", counter: "u64" } },
    HeldWrite: {
      fields: { image: "u32", name: "str", counter: "i64", argument: "str?", rows: "bytes" },
    },
    Frame: {
      fields: {
        author: "u32",
        draw: "u64",
        counter: "u64",
        push: "u64",
        stamp: "u64",
        needs: "Need[]",
        inserts: "Insert[]",
        fields: "FieldRow[]",
        held: "HeldWrite[]",
        writer: "bytes?",
        succeeds: "bytes?",
        images: "Image[]",
        unset: "Unset[]",
      },
    },
    Push: {
      fields: {
        mutationId: "str",
        logicalFingerprint: "str",
        commitSeq: "i64",
        runtime: "Runtime",
        runtimeAt: "u32",
        functionName: "str",
        args: "value",
        idPaths: "str[]",
        mutationTime: "f64",
        localSchedules: "str[]",
        inserts: "Insert[]",
        counter: "u64",
        clock: "i64",
        minted: "i64",
        fields: "FieldRow[]",
        held: "HeldRow[]",
        uploads: "u32",
        files: "File[]",
        afterImages: "Image[]",
        unset: "Unset[]",
        revisionCheckpoints: "Checkpoint[]",
      },
    },
  },
} as const;
