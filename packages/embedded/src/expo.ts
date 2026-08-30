/**
 * Expo native client entrypoint for embedded Convex.
 *
 * @packageDocumentation
 */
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
