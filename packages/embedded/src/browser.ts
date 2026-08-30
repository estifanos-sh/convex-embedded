/**
 * Browser client entrypoint for embedded Convex.
 *
 * @remarks
 * Import from `@estifanos-sh/convex-embedded/browser` when running Convex functions in
 * the browser with worker-owned Rust/WASM storage. Browser applications should
 * also install the Vite or unplugin adapter so the worker can load the local
 * Convex schema and function modules.
 *
 * @example
 * ```ts
 * import { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/browser";
 *
 * const client = new ConvexEmbeddedClient();
 * await client.open();
 * ```
 *
 * @packageDocumentation
 */
import { embeddedIdentity } from "virtual:convex-embedded/identity";
import { localModules } from "virtual:convex-embedded";
import { setEmbeddedIdentity } from "./browser/identity";
import { setBrowserLocalModules } from "./browser/client";

setEmbeddedIdentity(embeddedIdentity);
setBrowserLocalModules(localModules);

export { ConvexEmbeddedClient } from "./browser/client";
export {
  EMBEDDED_ERROR_CODES,
  EMBEDDED_SETTLEMENT_CODES,
  EmbeddedError,
  isEmbeddedError,
} from "./lib/error";
export type { EmbeddedErrorCode, EmbeddedSettlementCode } from "./lib/error";
export {
  EMBEDDED_UPLOAD_PATH,
  createConvexEmbeddedUploadFetch,
  type ConvexEmbeddedUploadFetch,
  type ConvexEmbeddedUploadFetchOptions,
} from "./browser/upload";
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
} from "./browser/client";
