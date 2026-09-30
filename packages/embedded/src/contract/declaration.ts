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
      pageArgs: "sha256:75356c3936a0a49ceb7b487bf1fa721c8d1f546692745a89466795a3e8a6b547",
      pullArgs: "sha256:046c01352360660bbe931b584ec268db278c6a57a94bae9a969710733d5aaf2b",
      pushArgs: "sha256:b124ace21293fe0ff974323544a1a05df699aa17293a2ca5536cc357368b6d9d",
      uploadArgs: "sha256:f9f72a6eccc11a1a71248996c02345459dfe1cf72659efe102d4f27a9d871ede",
      pageReturns: "sha256:72f1343be4358be4c4fb30fe9bdcb7331af81cca167c1a6efd2d0ecc0e5f557c",
      pullReturns: "sha256:db0a385a5c7406df93a350bf78877460c09a33400c11e391c877d30520a34ddc",
      pushReturns: "sha256:9da847e7b6d6b7591602390cd50e4966684de9f27030e14f6f8f4bb3d4f46b89",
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
} as const;
