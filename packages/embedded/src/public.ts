export { EmbeddedError } from "./lib/error";
export { Transaction, type TransactionClient } from "./runtime/transact";
export type { StagedGroup } from "./runtime/stage";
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
export type {
  PlanContainer,
  PlanGroup,
  PlanPlacementAnchor,
  PlanScalar,
  PlanScalarRun,
  PlanTarget,
  PlanTextAnchor,
  PlanToken,
} from "./merge/plan";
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
