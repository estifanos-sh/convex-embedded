/**
 * Bun implementation of the embedded Convex client.
 *
 * @remarks
 * Use this entrypoint for Bun processes — including `bun build --compile` single-file binaries —
 * that run embedded Convex functions against the Rust/NAPI storage backend.
 *
 * @packageDocumentation
 */
import {
  createEmbeddedAuthState,
  EmbeddedClient,
  type ConvexLocalModules,
  type ConvexModules,
  validateLoadedSetupIdentity,
} from "../runtime/client";
import { localGraphHash, localReferenceName } from "../local/internal";
import type { ConvexEmbeddedSchema } from "../schema/define";
import { openArtifactStore, validateStorageArtifact } from "../storage/artifact";
import { loadBunNativeModule } from "./native";

export type {
  AuthTokenFetcher,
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
} from "../runtime/client";
export type { ConvexEmbeddedSchema } from "../schema/define";

/**
 * Configuration for {@link ConvexEmbeddedClient}.
 *
 * @example
 * ```ts
 * const options = {
 *   schema,
 *   modules,
 *   path: ".convex-embedded/db.sqlite3",
 * } satisfies ConvexEmbeddedClientOptions;
 * ```
 *
 * @public
 */
export interface ConvexEmbeddedClientOptions {
  /**
   * Convex schema definition used to configure embedded storage indexes.
   *
   * @remarks
   * Pass the default export from the app's `convex/schema` module.
   */
  schema: ConvexEmbeddedSchema;

  /**
   * Convex function modules executed by the local JavaScript runtime.
   *
   * @remarks
   * Keys are Convex module paths and values are module exports or lazy module
   * loaders.
   */
  modules: ConvexModules;

  /**
   * Device-only function modules, imported when the client starts.
   *
   * @remarks
   * Keys are module paths relative to the app's local function directory, without an extension;
   * values are lazy module loaders. Exports that are not registrations are left alone.
   *
   * @example
   * ```ts
   * const local = { "sync/drafts": () => import("./local/sync/drafts.js") };
   * ```
   */
  local?: Record<string, () => Promise<unknown>>;

  /**
   * Filesystem path for the embedded database.
   *
   * @remarks
   * Parent directories must be writable by the Bun process.
   */
  path: string;

  /** Convex deployment URL. Omit it for a local-only runtime. */
  url?: string;

  /**
   * A `.node` addon the application required itself, used instead of the published platform
   * package.
   *
   * @remarks
   * `bun build --compile` embeds a `.node` file only when some module in the bundled graph names it
   * with a literal `require` specifier. The published platform packages are named that way already,
   * so a normal app needs nothing here. Pass this when the binary must carry an addon built from
   * source:
   *
   * ```ts
   * import { native } from "@estifanos-sh/convex-embedded/bun/native";
   *
   * const client = new ConvexEmbeddedClient({ schema, modules, path, native });
   * ```
   */
  native?: unknown;
}

/**
 * Bun embedded client backed by the Rust/NAPI storage artifact.
 *
 * @remarks
 * Convex functions execute in JavaScript in the current process; storage is provided by the
 * Rust/NAPI backend. The addon is loaded from this platform's published package, from
 * {@link ConvexEmbeddedClientOptions.native}, or from `CONVEX_EMBEDDED_NATIVE` when set.
 *
 * @public
 */
export class ConvexEmbeddedClient extends EmbeddedClient {
  /**
   * Creates a Bun embedded client backed by the Rust/NAPI storage artifact.
   *
   * @param options - Schema, function modules, and database path for the client.
   * Addon loading, schema setup, and database opening are deferred to
   * {@link EmbeddedClient.open}, which rejects if any of them fails.
   */
  constructor(options: ConvexEmbeddedClientOptions) {
    const authState = createEmbeddedAuthState();
    super({
      authState,
      hosted: options.url === undefined ? undefined : { url: options.url },
      start: async (setup) => {
        const local = options.local ? await namespaceLocalModules(options.local) : undefined;
        validateLoadedSetupIdentity(setup, local?.setupIdentities);
        const native =
          options.native === undefined
            ? loadBunNativeModule()
            : validateStorageArtifact(options.native, "ConvexEmbeddedClientOptions.native");
        return {
          schema: options.schema,
          modules: options.modules,
          localModules: local?.modules,
          localSetupIdentities: local?.setupIdentities,
          store: openArtifactStore(native.Store, options.path),
          authState,
          remote: options.url === undefined ? undefined : { url: options.url },
        };
      },
    });
  }
}

async function namespaceLocalModules(
  local: NonNullable<ConvexEmbeddedClientOptions["local"]>,
): Promise<{
  modules: ConvexLocalModules;
  setupIdentities: Record<string, string>;
}> {
  const setupIdentities: Record<string, string> = {};
  const entries = await Promise.all(
    Object.entries(local).map(async ([modulePath, load]) => {
      const loaded = await load();
      // Setup identity must originate in a generated local registry. Bun deliberately does not
      // accept a caller-provided graph token or derive one from executable text: an unstamped
      // registration remains usable as a normal local function but fails closed for `open(setup)`.
      if (typeof loaded === "object" && loaded !== null) {
        for (const value of Object.values(loaded as Record<string, unknown>)) {
          const reference = localReferenceName(value);
          const graphHash = localGraphHash(value);
          if (reference !== undefined && graphHash !== undefined) {
            setupIdentities[reference] = graphHash;
          }
        }
      }
      return [`local/${modulePath}`, async () => loaded] as const;
    }),
  );
  return { modules: Object.fromEntries(entries), setupIdentities };
}
