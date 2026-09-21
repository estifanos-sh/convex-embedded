import { embeddedIdentity } from "virtual:convex-embedded/identity";
import { localModules } from "virtual:convex-embedded";
import { setEmbeddedIdentity } from "./browser/identity";
import { setBrowserLocalModules } from "./browser/client";

setEmbeddedIdentity(embeddedIdentity);
setBrowserLocalModules(localModules);

export { ConvexEmbeddedClient } from "./browser/client";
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
export {
  createConvexEmbeddedUploadFetch,
  type ConvexEmbeddedUploadFetch,
  type ConvexEmbeddedUploadFetchOptions,
} from "./runtime/upload";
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
} from "./browser/client";
export type {
  PlanContainer,
  PlanGroup,
  PlanPlacementAnchor,
  PlanScalar,
  PlanTarget,
  PlanTextAnchor,
  PlanToken,
} from "./merge/plan";
export type { EmbeddedRevision } from "./contract/revision";
