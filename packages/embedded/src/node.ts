export { ConvexEmbeddedClient } from "./node/client";
export { EmbeddedError, embeddedError } from "./lib/error";
export type { EmbeddedErrorCode, EmbeddedSettlementCode } from "./lib/error";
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
} from "./runtime/client";
export type {
  PlanContainer,
  PlanGroup,
  PlanPlacementAnchor,
  PlanScalar,
  PlanTarget,
  PlanTextAnchor,
  PlanToken,
} from "./merge/plan";
export {
  createConvexEmbeddedUploadFetch,
  type ConvexEmbeddedUploadFetch,
  type ConvexEmbeddedUploadFetchOptions,
} from "./runtime/upload";
export type {
  ConvexEmbeddedClientOptions,
  ConvexEmbeddedSchema,
  ConvexLocalModules,
  ConvexModules,
  EmbeddedConnectionError,
  EmbeddedConnectionErrorCode,
  EmbeddedConnectionState,
  EmbeddedLocalConnectionState,
  EmbeddedReplicationConnectionState,
  EmbeddedSpan,
  EmbeddedSpanAttributes,
  EmbeddedSpanEvent,
  OpenTelemetry,
  Watch,
} from "./node/client";
export type { EmbeddedRevision } from "./contract/revision";
