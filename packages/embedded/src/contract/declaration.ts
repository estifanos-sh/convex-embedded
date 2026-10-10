/**
 * The wire surface the hosted endpoints serve and the bounds the server owns: the one declaration
 * of them. `tool contract` evaluates this module,
 * folds each value into its contract ID, and generates both languages' constants from it. The
 * endpoints' validators are not declared here: `tool contract` digests what they export into the
 * generated `WIRE_SURFACE`, so a transport change rotates the wire contract by itself.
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
          "replicaRoot",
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
