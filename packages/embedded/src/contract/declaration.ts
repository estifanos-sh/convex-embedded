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
          "args",
          "checkpointId",
          "cursor",
          "field",
          "functionName",
          "kind",
          "rowId",
          "runtime",
          "table",
        ],
      },
      causal: {
        fields: ["args", "cursor", "field", "functionName", "kind", "rowId", "runtime", "table"],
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
      pullArgs: "sha256:c36464fe6a73faffc828be09187d65333954d5fa2650df2f87c396fa2bd3862b",
      pushArgs: "sha256:c2ebc6bc218f8a4ad8948f14fa3348cac8a5ebda9751006604fff301dde63210",
      uploadArgs: "sha256:b7a315ee6dac6ccb6aafb8572a4ae209d1c42fe4a4d335377c15c3e8f1a24cec",
      pageReturns: "sha256:14a1175ffb81e87eb2400cd00968a98d1938e4081851b8326eed694b70a7439c",
      pullReturns: "sha256:e624479c3b30ce1bb7f7cd81b9db383b2c66dc1c02911357b51f77ec098fb9c6",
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
  replay: {
    owner: "server",
    windowMs: 60000,
  },
  /**
   * What one request may carry or ask for, which the device and the deployment each enforce: rows
   * per page, pages per re-run, pages an inbox lists, and the characters of a settlement's reason.
   */
  requests: {
    owner: "server",
    pageRows: 64,
    pageBatch: 6,
    inboxPages: 64,
    reasonChars: 512,
  },
} as const;
