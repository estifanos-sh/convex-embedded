/**
 * The wire surface the hosted endpoints serve and the bounds the server owns: the one declaration
 * of them. `tool contract` evaluates this module,
 * folds each value into its contract ID, and generates both languages' constants from it. The
 * validator pins are checked against the endpoints' exported validators by the contract unit test,
 * so a transport change fails there until its pin is edited here.
 */
export const WIRE_DECLARATION = {
  surface: {
    endpoints: {
      page: "embedded:page",
      pull: "embedded:pull",
      push: "embedded:push",
    },
    pull: {
      identity: {
        fields: ["contractIds", "kind"],
      },
      inbox: {
        fields: ["epoch", "kind", "replicaId", "runtime"],
      },
      checkpoint: {
        fields: [
          "checkpointId",
          "cursor",
          "epoch",
          "field",
          "kind",
          "pageId",
          "replicaId",
          "rowId",
          "runtime",
          "table",
        ],
      },
      causal: {
        fields: ["epoch", "kind", "pageId", "reads", "replicaId", "runtime"],
      },
      watch: {
        fields: ["epoch", "kind", "pageId", "replicaId", "runtime"],
      },
      open: {
        fields: [
          "after",
          "args",
          "boundary",
          "end",
          "epoch",
          "functionName",
          "kind",
          "replicaId",
          "runtime",
          "watch",
        ],
        optional: ["after", "boundary", "end", "watch"],
      },
      rerun: {
        fields: ["epoch", "kind", "pageIds", "replicaId", "runtime", "watch"],
        optional: ["watch"],
      },
    },
    push: {
      mutation: {
        fields: [
          "afterImages",
          "args",
          "commitSeq",
          "consumedSeq",
          "merge",
          "functionName",
          "inserts",
          "kind",
          "logicalFingerprint",
          "mutationId",
          "mutationTime",
          "randomSeed",
          "reads",
          "replicaId",
          "replayId",
          "revisionCheckpoints",
          "runtime",
          "schedules",
          "uploads",
        ],
      },
      progress: {
        fields: ["consumedSeq", "kind", "replicaId", "runtime"],
      },
      upload: {
        fields: ["kind", "localStorageId", "replicaId", "runtime", "sha256", "size"],
      },
      uploaded: {
        fields: ["kind", "localStorageId", "replicaId", "runtime", "storageId"],
      },
    },
    errors: ["EMBEDDED_PROTOCOL_MISMATCH"],
    validators: {
      pageArgs: "sha256:c259281db3e74f823f1356e2701bcc058f1b772ecf041f49578f2d5cc1b0dec1",
      pullArgs: "sha256:f2ff4e815950c5c3d12f96e3aed56ad7519064dd8cd6f0480a99a72d84e0a8b9",
      pushArgs: "sha256:dc24ff849e18ce2c7ed0693549827541a53bbaa264a25b772f294f1584520b86",
      pageReturns: "sha256:f348605f87e5cd0417160684f307ab47a01561dc1681f9e6f5345c045dcd605a",
      pullReturns: "sha256:41ea1749cc0c0ee1c3f1ce9a6f1723635ad91f48174a1cd687215be5ecebfe0a",
      pushReturns: "sha256:fd33dcd69f3bdf375bb2824a9a25fc95b22ffeab91e6be4e143b3c137d69595a",
    },
    discriminators: {
      pull: ["identity", "inbox", "checkpoint", "causal", "watch", "open", "rerun"],
      push: ["mutation", "progress", "upload", "uploaded"],
    },
  },
  checkpoint: {
    owner: "server",
    chunkBytes: 196608,
  },
  /**
   * What one request may carry or ask for, which the device and the deployment each enforce: rows
   * per page, pages per re-run, pages an inbox lists, the fields one history read names, and the
   * characters of a settlement's reason.
   */
  requests: {
    owner: "server",
    pageRows: 64,
    pageBatch: 6,
    inboxPages: 64,
    historyFields: 16,
    reasonChars: 512,
  },
} as const;
