import type { Wire } from "../../../../docs/spec/sync/contracts.yaml";
import type { Seeded } from "../../../../docs/spec/fields/log.yaml";
import type { Begin } from "../../../../docs/spec/sync/reset.md";
import type { Forward } from "../../../../docs/spec/sync/push.yaml";
import type { Barrier } from "../../../../docs/spec/mutations/online.yaml";
import type { Members } from "../../../../docs/spec/sync/peers.yaml";
import type { Reserve, Bind, Partitioned } from "../../../../docs/spec/files/upload.yaml";

/** {@link Wire}, {@link Seeded}, {@link Begin}, {@link Forward}, {@link Barrier}, {@link Members}, {@link Reserve}, {@link Bind}, {@link Partitioned} */
export const ENVELOPE_DECLARATION = {
  requests: ["PushRequest", "PullRequest"],
  answers: ["UploadAnswer", "OpenAnswer"],
  types: {
    Row: { fields: { table: "str", rowId: "str" } },
    // docs/spec/sync/drift.yaml, Diverged
    Answered: { fields: { writer: "bytes", through: "u64?", retired: "bytes[]?" } },
    Unshown: { fields: { field: "str", replica: "str", counter: "u64" } },
    Cursor: { fields: { ts: "i64", seq: "f64" } },
    TailFollow: {
      fields: {
        table: "str",
        rowId: "str",
        name: "str",
        field: "str",
        cap: "str?",
        upTo: "i64?",
        cursor: "Cursor|null",
        own: "str?",
        bound: "i64?",
      },
    },
    PullRequest: {
      tag: "kind",
      variants: {
        identity: { contractIds: "str[]", answered: "Answered?" },
        contract: {},
        lookup: { rows: "Row[]" },
        owed: { rows: "Unshown[]" },
        tail: { follows: "TailFollow[]" },
        status: { writer: "str", field: "str", record: "u64?" },
        markers: { member: "str" },
        directory: { after: "i64?" },
        homes: { root: "str", keys: "str[]" },
      },
    },
    Barred: { values: ["sealed", "unheld", "limit"] },
    Seeded: {
      fields: {
        table: "str",
        rowId: "str",
        field: "str",
        digest: "str",
        cap: "str?",
        upTo: "i64?",
      },
    },
    PushRequest: {
      tag: "kind",
      variants: {
        upload: {
          replicaId: "str",
          localStorageId: "str",
          partition: "str",
          sha256: "str",
          size: "u64",
          sealed: "strOrFalse",
          contract: "str",
          epoch: "str|null",
        },
        uploaded: {
          replicaId: "str",
          localStorageId: "str",
          partition: "str",
          storageId: "str",
          contract: "str",
          epoch: "str|null",
        },
        open: { contract: "str", epoch: "str|null", fields: "Seeded[]" },
        reset: { contract: "str" },
        directory: {
          contract: "str",
          replicaId: "str",
          key: "bytes",
          relay: "str?",
          proof: "bytes",
          published: "bytes",
        },
        // docs/spec/storage/outbox.md, Twice
        refuse: {
          replicaId: "str",
          mutationId: "str",
          next: "u64?",
          partition: "str",
          replicaRoot: "str?",
          contract: "str",
          refusal: "Barred",
        },
        forward: {
          replicaId: "str",
          mutationId: "str",
          next: "u64?",
          partition: "str",
          replicaRoot: "str?",
          contract: "str",
          // docs/spec/fields/base.yaml, Restart
          crossed: "bool",
          // docs/spec/sync/reset.md, Pushed
          epoch: "str|null",
          functionName: "str",
          args: "value",
        },
      },
    },
    UploadAnswer: {
      variants: {
        url: { uploadUrl: "str" },
        stored: { storageId: "str" },
        unbound: { unbound: "true" },
      },
    },
    Grant: { fields: { field: "str", cap: "str", upTo: "i64" } },
    OpenAnswer: { fields: { fields: "Grant[]" } },
  },
} as const;
