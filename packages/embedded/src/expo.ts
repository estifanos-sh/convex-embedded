import "./expo/crypto";

export { ConvexEmbeddedClient } from "./expo/client";
export {
  EMBEDDED_ERROR_CODES,
  EMBEDDED_SETTLEMENT_CODES,
  EmbeddedError,
  embeddedError,
} from "./lib/error";
export type { EmbeddedErrorCode, EmbeddedSettlementCode } from "./lib/error";
export type {
  CountHandle,
  CountOptions,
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
export type {
  ConvexEmbeddedClientOptions,
  ConvexEmbeddedSchema,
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
} from "./expo/client";
