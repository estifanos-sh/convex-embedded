import "./expo/crypto";

export { ConvexEmbeddedClient } from "./expo/client";
export {
  EMBEDDED_ERROR_CODES,
  EMBEDDED_SETTLEMENT_CODES,
  EmbeddedError,
  isEmbeddedError,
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
  AuthTokenFetcher,
  ConvexEmbeddedClientOptions,
  ConvexEmbeddedSchema,
  EmbeddedConnectionError,
  EmbeddedConnectionErrorCode,
  EmbeddedConnectionState,
  EmbeddedLocalConnectionState,
  EmbeddedMutationCause,
  EmbeddedMutationSettlement,
  EmbeddedReplicationConnectionState,
  EmbeddedRetainedRevision,
  Watch,
} from "./expo/client";
