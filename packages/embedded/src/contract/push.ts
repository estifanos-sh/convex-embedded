import type { Queued } from "../../../../docs/spec/sync/push.yaml";
import type { Framed } from "../../../../docs/spec/mutations/nested.yaml";
import type { Named } from "../../../../docs/spec/mutations/revisions.yaml";

/** {@link Queued}, {@link Framed}, {@link Named} */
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
