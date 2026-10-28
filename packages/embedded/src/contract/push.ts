import type { Named } from "../../../../docs/spec/mutations/revisions.yaml";

/**
 * A local mutation as its device queues it for its push: everything the replay sends, and nothing
 * the store can derive. `tools/generate.ts` generates the types and binary codecs
 * from it (`crates/storage/src/types/push.rs` among them) and folds it into the
 * `storage` and `host` identities. The push endpoint's JSON is built from it only as the request is
 * sent.
 *
 * An insert's, schedule's, upload's, file's and revision checkpoint's ordinal is its place in its
 * list, and each names the record's own mutation. `files` names, by the id the device minted, each
 * file its run stored, which the device uploads before the record and the replay's `store` answers.
 * A `create` or `retain` checkpoint names the revision by the content address its device gave it,
 * which the replay keeps. `bases` names, by `fieldRef`, the seq each collaborative field of a row
 * the run read, and each field it wrote, stood on, and its `floor`, the lowest seq the field's
 * pending records then stood on (their pins), which the deployment's `B` at that seq folds them
 * from, so the field's pin holds there until the push is answered: the store fills it in the commit
 * that queues the push, where it holds them. An image's `collaborative` names the fields the
 * write's record changes, which the store fills in the same commit from the record it authors, and
 * holds none of their values: the field store renders a refused write's after-image at its record
 * ({@link Named}), so a write's envelope costs what it changed, never the field.
 *
 * As the store holds a push, an image's `value` is what its write left in each field that differs
 * from the row's queued base, and `unset` names, by the image's place in `afterImages`, each field
 * the base holds that the write left absent. The base is the row's image in the first push the
 * queue held for it since the queue was last empty, kept once beside the queue until it empties
 * (`crates/storage/src/store/origin.rs`), so a queued keystroke costs what it changed, never the
 * row. Its `runtime` is held once beside the queue, among the partition's queued runtimes, which
 * `runtimeAt` names by its place, and its strings are empty. Its `mutationId` is empty, the key
 * the store holds it under naming it, and so is its `logicalFingerprint`, the hash of the push
 * whole but for its images and `runtimeAt`. Every read of a push rebuilds each image whole
 * against its base, names its runtime's strings and its mutation id again and hashes its
 * fingerprint, and `unset` is empty.
 */
export const PUSH_DECLARATION = {
  root: "Push",
  types: {
    Runtime: { fields: { schemaHash: "str", moduleGraphHash: "str", contractId: "str" } },
    Insert: { fields: { table: "str", localId: "id" } },
    Read: { fields: { table: "str", rowId: "id" } },
    Base: { fields: { ref: "str", seq: "i64", floor: "i64" } },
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
    Checkpoint: {
      fields: {
        operation: "str",
        table: "str",
        rowId: "id",
        revId: "str?",
        revision: "value?",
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
        reads: "Read[]",
        bases: "Base[]",
        uploads: "u32",
        files: "str[]",
        afterImages: "Image[]",
        unset: "Unset[]",
        revisionCheckpoints: "Checkpoint[]",
      },
    },
  },
} as const;
