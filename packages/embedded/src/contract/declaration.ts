import type { Wire } from "../../../../docs/spec/sync/contracts.yaml";
/** {@link Wire} */
export const WIRE_DECLARATION = {
  surface: {
    endpoints: {
      pull: "embedded:pull",
      push: "embedded:push",
    },
    /** docs/spec/mutations/replay.yaml, Transport */
    transport: "_embedded/transport",
    run: "embeddedRun",
    /** docs/spec/sync/pages.yaml, Transport */
    read: { module: "_embedded/read", argument: "embeddedRead", args: "args" },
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
        fields: ["kind", "pageId", "replicaId", "runtime"],
      },
      open: {
        fields: [
          "after",
          "args",
          "boundary",
          "end",
          "functionName",
          "kind",
          "replicaId",
          "runtime",
        ],
        optional: ["after", "boundary", "end"],
      },
      rerun: {
        fields: ["base", "kind", "pageId", "replicaId", "runtime"],
      },
      placed: {
        fields: ["counter", "field", "kind", "replicaId", "runtime"],
      },
    },
    push: {
      push: {
        fields: [
          "acked",
          "deployment",
          "kind",
          "pending",
          "pins",
          "record",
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
      pull: ["identity", "feed", "snapshot", "placed"],
      read: ["open", "rerun", "rows"],
      push: ["push", "upload", "uploaded", "open", "close"],
    },
  },
  // docs/spec/sync/contracts.yaml, Requests
  requests: {
    owner: "server",
    reasonChars: 512,
  },
} as const;
