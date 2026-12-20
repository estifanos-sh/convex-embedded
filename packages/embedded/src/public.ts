export { EmbeddedError } from "./lib/error";
export type { EmbeddedErrorCode } from "./lib/error";
export type { AdmissionCode, CapabilityCode } from "./lib/refusal";
export type { EmbeddedSchema } from "./schema/define";
export type { OpenTelemetry } from "./client/otel";
export type {
  EmbeddedSpan,
  EmbeddedSpanAttributes,
  EmbeddedSpanEvent,
  EmbeddedSpanFailure,
  Watch,
} from "./client/client";
export type { EmbeddedRevision } from "./contract/revision";
export type {
  EmbeddedConnectionError,
  PausedState,
  PeerMember,
  PeerRefusal,
  ProtocolState,
  PeerRoom,
  PeersState,
} from "./client/connection";
export { UploadFetch, type ConvexEmbeddedUploadFetch } from "./client/upload";
