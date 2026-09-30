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
          "epoch",
          "field",
          "functionName",
          "kind",
          "rowId",
          "runtime",
          "table",
        ],
      },
      causal: {
        fields: [
          "args",
          "cursor",
          "epoch",
          "field",
          "functionName",
          "kind",
          "rowId",
          "runtime",
          "table",
        ],
      },
      watch: {
        fields: ["epoch", "kind", "pageId", "replicaId", "runtime"],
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
          "resultHash",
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
      pageArgs: "sha256:2ec7b5b815d0c49b86cc0414f0602b9f90ee0d8723d0124263c5194b17fcd80e",
      pullArgs: "sha256:59824fbe8411c70a61c20a5c8f5a19fd43bd1c9f1eb46a23d07f940f3658075a",
      pushArgs: "sha256:b124ace21293fe0ff974323544a1a05df699aa17293a2ca5536cc357368b6d9d",
      uploadArgs: "sha256:f9f72a6eccc11a1a71248996c02345459dfe1cf72659efe102d4f27a9d871ede",
      pageReturns: "sha256:434c9c60cf2ed7aed4fa260e54a9a3d6dbd475aaba9395bbf0954d586a5c1bad",
      pullReturns: "sha256:5c54c1092c32a0e7bac239564a22d6d4721a772ebcce464511a235e85a0d8089",
      pushReturns: "sha256:9da847e7b6d6b7591602390cd50e4966684de9f27030e14f6f8f4bb3d4f46b89",
      uploadReturns: "sha256:c05bca28b5c0c0f682a56982774d482fc0647d009e429e3f452e2337c5782986",
    },
    discriminators: {
      pull: ["identity", "inbox", "checkpoint", "causal", "watch"],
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
} as const;
