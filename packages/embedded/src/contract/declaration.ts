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
    errors: ["EMBEDDED_PROTOCOL_MISMATCH"],
  },
  // docs/spec/sync/contracts.yaml, Requests
  requests: {
    owner: "server",
    reasonChars: 512,
  },
} as const;
