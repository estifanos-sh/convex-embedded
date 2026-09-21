import { embeddedIdentity } from "virtual:convex-embedded/identity";
import { localModules } from "virtual:convex-embedded";
import { BundleIdentity } from "./browser/identity";
import { BrowserClient, type ConvexEmbeddedClientOptions } from "./browser/client";

/**
 * A browser client backed by the dedicated-worker OPFS runtime.
 *
 * @extends EmbeddedClient
 * @remarks The page realm coordinates lifecycle and exposes the client API while the worker owns
 * durable storage and merge execution.
 * @public
 */
export class ConvexEmbeddedClient extends BrowserClient {
  /**
   * Creates a browser client without opening its worker or OPFS store.
   *
   * @param options Browser storage and optional hosted replication settings.
   */
  constructor(options: ConvexEmbeddedClientOptions = {}) {
    const bundle = BundleIdentity.decode(embeddedIdentity);
    if (bundle === undefined) {
      throw new Error("ConvexEmbeddedClient received a malformed bundle identity.");
    }
    super(options, bundle, localModules);
  }
}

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
  UploadFetch,
  type ConvexEmbeddedUploadFetch,
  type ConvexEmbeddedUploadFetchOptions,
} from "./runtime/upload";
export type {
  ConvexEmbeddedClientOptions,
  EmbeddedSchema,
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
