import type { Wire } from "../../../../docs/spec/sync/contracts.yaml";
/** {@link Wire} */
export const WIRE_DECLARATION = {
  surface: {
    endpoints: {
      push: "embedded:push",
    },
    /** docs/spec/mutations/replay.yaml, Transport */
    transport: "_embedded/transport",
    run: "embeddedRun",
    /** docs/spec/sync/pages.yaml, Transport */
    read: { module: "_embedded/read", argument: "embeddedRead", args: "args" },
    recordTag: "embedded-record:",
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
    },
    errors: ["EMBEDDED_PROTOCOL_MISMATCH"],
    discriminators: {
      pull: ["identity", "placed"],
      read: ["open", "rerun", "rows"],
      push: ["push", "upload", "uploaded"],
    },
  },
  // docs/spec/sync/contracts.yaml, Requests
  requests: {
    owner: "server",
    reasonChars: 512,
  },
} as const;
