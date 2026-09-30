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
      pushArgs: "sha256:d8212c7dc08438ebe99fc8100ac3eefc936430453b7c51ba015852386e2f4112",
      uploadArgs: "sha256:f9f72a6eccc11a1a71248996c02345459dfe1cf72659efe102d4f27a9d871ede",
      pageReturns: "sha256:c312e6b784cb5641fcb68e6bd95daf6bfd660bca6b6bfc21d3cc4edcc52d4f44",
      pullReturns: "sha256:fc9bf14a023f6851e3a52f6e8a6bd850cfc90e9089cea64659c15fbf30c0e2b4",
      pushReturns: "sha256:75474c106a968d6efdc2082911ccba8dabd8496bcf21a27bfc72c026f049e03e",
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
