export { EmbeddedError } from "./lib/error";
export type { EmbeddedErrorCode } from "./lib/error";
export type {
  CountHandle,
  CountOptions,
  DocChange,
  DocContainerHandle,
  DocHandle,
  DocOptions,
  DocStatus,
  SetHandle,
  SetOptions,
  TextHandle,
  TextOptions,
} from "./runtime/field";
export type { PlanScalar, PlanScalarRun, PlanToken } from "./merge/plan";
export type {
  EmbeddedConnectionError,
  EmbeddedConnectionErrorCode,
  EmbeddedConnectionState,
  EmbeddedLocalConnectionState,
  EmbeddedReplicationConnectionState,
} from "./runtime/connection";
export type { EmbeddedSchema } from "./schema/define";
export type { OpenTelemetry } from "./runtime/otel";
export type {
  EmbeddedSpan,
  EmbeddedSpanAttributes,
  EmbeddedSpanEvent,
  Watch,
} from "./runtime/client";
export type { EmbeddedRevision } from "./contract/revision";
export { UploadFetch, type ConvexEmbeddedUploadFetch } from "./runtime/upload";
