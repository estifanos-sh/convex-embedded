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
      live: {
        fields: ["args", "functionName", "kind", "runtime"],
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
      cursor: {
        fields: ["args", "boundary", "cursor", "functionName", "kind", "path", "runtime"],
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
      pageArgs: "sha256:405563b59d76ed7a868918c93c8626ac74d2337be5cbb64245a8ca19dce4bcf4",
      pullArgs: "sha256:80db09865a2f42631a2131e8d84b6b37ec4cb9df95dfbb7db47338f4dc52a1f4",
      pushArgs: "sha256:e340662acf18c5d30939e25009c1700d99b2c67a7ec491fbef078dca139d0370",
      uploadArgs: "sha256:f9f72a6eccc11a1a71248996c02345459dfe1cf72659efe102d4f27a9d871ede",
      pageReturns: "sha256:434c9c60cf2ed7aed4fa260e54a9a3d6dbd475aaba9395bbf0954d586a5c1bad",
      pullReturns: "sha256:d1662f6eb2c458fcb13de56e3691ce3fc5782e30f445791afbd8248b574cdc8b",
      pushReturns: "sha256:9da847e7b6d6b7591602390cd50e4966684de9f27030e14f6f8f4bb3d4f46b89",
      uploadReturns: "sha256:c05bca28b5c0c0f682a56982774d482fc0647d009e429e3f452e2337c5782986",
    },
    discriminators: {
      pull: ["identity", "inbox", "live", "checkpoint", "causal", "cursor"],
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
