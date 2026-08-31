/**
 * Bun client entrypoint for embedded Convex.
 *
 * @remarks
 * Import from `@estifanos-sh/convex-embedded/bun` when running Convex functions in a Bun process
 * with the Rust/NAPI storage backend. The addon is named with a literal `require` specifier per
 * target, so `bun build --compile` embeds it into a single-file binary with no extra configuration.
 *
 * @example
 * ```ts
 * import { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/bun";
 * import { api } from "../convex/_generated/api";
 * import schema from "../convex/schema";
 *
 * const client = new ConvexEmbeddedClient({
 *   schema,
 *   modules: {},
 *   path: ".convex-embedded/db.sqlite3",
 * });
 * await client.open();
 * await client.query(api.todos.list, {});
 * ```
 *
 * @packageDocumentation
 */
export { ConvexEmbeddedClient } from "./bun/client";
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
  ConvexLocalModules,
  ConvexModules,
  EmbeddedConnectionError,
  EmbeddedConnectionErrorCode,
  EmbeddedConnectionState,
  EmbeddedLocalConnectionState,
  EmbeddedMutationCause,
  EmbeddedMutationSettlement,
  EmbeddedReplicationConnectionState,
  EmbeddedRetainedRevision,
  Watch,
} from "./bun/client";
