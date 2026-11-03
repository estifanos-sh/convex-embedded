/**
 * The wire surface the hosted endpoints serve and the bounds the server owns: the one declaration
 * of them. `tools/generate.ts` evaluates this module, folds each value into its contract ID, and
 * generates both languages' constants from it. The endpoints' validators are not declared here:
 * `tools/generate.ts` digests what they export into the generated `WIRE_SURFACE`, so a transport
 * change rotates the wire contract by itself.
 */
export const WIRE_DECLARATION = {
  surface: {
    endpoints: {
      page: "embedded:page",
      pull: "embedded:pull",
      push: "embedded:push",
    },
    transport: "_embedded/transport",
    recordTag: "embedded-record:",
    pull: {
      identity: {
        fields: ["contractIds", "kind"],
      },
      feed: {
        fields: ["after", "cap", "field", "kind", "limit", "runtime", "seq"],
        optional: ["cap"],
      },
      snapshot: {
        fields: ["after", "cap", "hold", "kind", "runtime"],
        optional: ["cap"],
      },
      watch: {
        fields: ["era", "kind", "pageId", "replicaId", "runtime"],
      },
      open: {
        fields: [
          "after",
          "args",
          "boundary",
          "end",
          "era",
          "functionName",
          "kind",
          "replicaId",
          "runtime",
        ],
        optional: ["after", "boundary", "end"],
      },
      rerun: {
        fields: ["base", "era", "kind", "pageId", "replicaId", "runtime"],
      },
      placed: {
        fields: ["counter", "field", "kind", "replicaId", "runtime"],
      },
    },
    push: {
      batch: {
        fields: [
          "acked",
          "deployment",
          "kind",
          "pending",
          "pins",
          "records",
          "replicaId",
          "runtime",
        ],
      },
      upload: {
        fields: ["kind", "localStorageId", "replicaId", "runtime", "sha256", "size"],
      },
      uploaded: {
        fields: ["kind", "localStorageId", "replicaId", "runtime", "storageId"],
      },
      open: {
        fields: ["cap", "deployment", "field", "kind", "pending", "replicaId", "runtime", "seq"],
        optional: ["cap"],
      },
      close: {
        fields: ["cap", "hold", "kind", "runtime"],
        optional: ["cap"],
      },
    },
    errors: ["EMBEDDED_PROTOCOL_MISMATCH"],
    discriminators: {
      pull: ["identity", "feed", "snapshot", "span", "rows", "open", "rerun", "placed"],
      push: ["batch", "upload", "uploaded", "open", "close"],
    },
  },
  /**
   * What one request may carry or ask for, which the device and the deployment each enforce: rows
   * per page and the characters of a settlement's reason.
   */
  requests: {
    owner: "server",
    pageRows: 64,
    reasonChars: 512,
  },
} as const;
