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
      upload: "embedded:upload",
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
    },
    upload: {
      fields: ["contentType", "localStorageId", "runtime", "sha256", "size"],
      optional: ["contentType"],
      constraints: {
        localStorageId: "nonempty",
        sha256: "lowercase-hex-64",
        size: "safe-nonnegative-integer",
        runtime: "exact-current",
      },
    },
    errors: ["EMBEDDED_PROTOCOL_MISMATCH"],
    validators: {
      pageArgs: "sha256:d540539c7d060ba282fdb05282899b75ab98bafbc5b8a4858606daf81611c6f4",
      pullArgs: "sha256:f2ff4e815950c5c3d12f96e3aed56ad7519064dd8cd6f0480a99a72d84e0a8b9",
      pushArgs: "sha256:c2ebc6bc218f8a4ad8948f14fa3348cac8a5ebda9751006604fff301dde63210",
      uploadArgs: "sha256:b7a315ee6dac6ccb6aafb8572a4ae209d1c42fe4a4d335377c15c3e8f1a24cec",
      pageReturns: "sha256:1c3fa2e981fc2fbd4801350d0dce6b995db35b83abf4a3e35e7293ecc77e7c2a",
      pullReturns: "sha256:4ee8e23fe3b6b24eab67a1c0b65789758a66a37a27d1a471511137ff1eabf35a",
      pushReturns: "sha256:9ad63e61559117192eed5431f86a10b3e4066dfd05abf54dafe09c2fee16553f",
      uploadReturns: "sha256:c05bca28b5c0c0f682a56982774d482fc0647d009e429e3f452e2337c5782986",
    },
    discriminators: {
      pull: ["identity", "inbox", "checkpoint", "causal", "watch", "open", "rerun"],
      push: ["mutation", "progress"],
    },
  },
  checkpoint: {
    owner: "server",
    chunkBytes: 196608,
    maxBytes: 12582912,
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
