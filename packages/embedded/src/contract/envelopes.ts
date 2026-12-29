import type { Subject } from "../../../../docs/spec/patterns.yaml";
import type { Wire } from "../../../../docs/spec/sync/contracts.yaml";
import type { Begin } from "../../../../docs/spec/sync/reset.md";
import type { Forward } from "../../../../docs/spec/sync/push.yaml";
import type { Barrier } from "../../../../docs/spec/mutations/online.yaml";
import type { Members } from "../../../../docs/spec/sync/peers.yaml";
import type { Reserve, Bind } from "../../../../docs/spec/files/upload.yaml";

/** {@link Wire}, {@link Begin}, {@link Forward}, {@link Barrier}, {@link Members}, {@link Reserve}, {@link Bind}, {@link Subject} */
export const ENVELOPE_DECLARATION = {
  requests: ["PushRequest", "PullRequest"],
  answers: ["UploadAnswer"],
  types: {
    Row: { fields: { table: "str", rowId: "str" } },
    // docs/spec/sync/drift.yaml, Diverged
    Answered: { fields: { writer: "bytes", through: "u64?" } },
    PullRequest: {
      variants: {
        identity: { contractIds: "str[]", answered: "Answered?" },
        contract: {},
        lookup: { rows: "Row[]" },
        status: { writer: "str", field: "str", record: "u64?" },
        markers: { member: "str" },
        directory: { after: "i64?" },
        homes: { root: "str", keys: "str[]" },
      },
    },
    Barred: { values: ["sealed", "unheld", "limit"] },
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
  },
} as const;
