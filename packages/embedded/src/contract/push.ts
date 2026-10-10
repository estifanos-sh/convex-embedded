/**
 * A local mutation as its device queues it for its push: everything the replay sends, and nothing
 * the store can derive. `tool contract` generates both languages' types and binary codecs from it
 * (`crates/storage/src/types/push.rs` and `src/storage/push.ts`) and folds it into the `storage`
 * and `mobile` identities. The push endpoint's JSON is built from it only as the request is sent.
 *
 * An insert's, schedule's, upload's and revision checkpoint's ordinal is its place in its list,
 * and each names the record's own mutation. A `create` or `retain` checkpoint names the revision
 * by the content address its device gave it, which the replay keeps.
 */
export const PUSH_DECLARATION = {
  root: "Push",
  types: {
    Runtime: { fields: { schemaHash: "str", moduleGraphHash: "str", contractId: "str" } },
    Insert: { fields: { table: "str", localId: "str" } },
    Witness: { fields: { field: "str", cursor: "bigint?" } },
    Read: { fields: { table: "str", rowId: "str", merge: "Witness[]" } },
    Image: {
      tag: "content",
      variants: {
        value: {
          table: "str",
          rowId: "str",
          value: "value",
          collaborative: "value?",
          creationTime: "f64",
        },
        deleted: { table: "str", rowId: "str" },
      },
    },
    Checkpoint: {
      fields: {
        operation: "str",
        table: "str",
        rowId: "str",
        revId: "str?",
        revision: "value?",
        idPaths: "str[]",
      },
    },
    Effect: { fields: { table: "str", rowId: "str", field: "str", effectId: "bytes" } },
    Push: {
      fields: {
        mutationId: "str",
        replayId: "str",
        logicalFingerprint: "str",
        commitSeq: "i64",
        runtime: "Runtime",
        functionName: "str",
        args: "value",
        idPaths: "str[]",
        mutationTime: "f64",
        randomSeed: "str",
        localSchedules: "str[]",
        inserts: "Insert[]",
        reads: "Read[]",
        uploads: "u32",
        afterImages: "Image[]",
        merge: "Effect[]",
        revisionCheckpoints: "Checkpoint[]",
      },
    },
  },
} as const;
