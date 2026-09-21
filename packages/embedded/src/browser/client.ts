import { EmbeddedAuthState, EmbeddedClient, stamp } from "../runtime/client";
import { validateLocalSetup } from "../local/internal";
import type { BundleIdentity } from "./identity";
import { Opfs } from "./opfs";
import type { EmbeddedWorker, RuntimeIdentity } from "./protocol";
import type { LocalModuleMap } from "../runtime/runner";
import { WorkerRunner } from "./proxy";
import { browserStorageId, browserStoragePath } from "./storage";

export type {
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
} from "../runtime/client";
export type { EmbeddedSchema } from "../schema/define";

/**
 * Browser client configuration.
 *
 * @remarks Omit `url` for a device-only client; supplying it enables hosted replication.
 * @public
 */
export interface ConvexEmbeddedClientOptions {
  /** Value sent in the Convex-Client request header when hosted replication is enabled. */
  convexClientHeader?: string;
  /** Hosted Convex deployment URL. Omit it to keep all work on this device. */
  url?: string;

  /** @internal */
  readonly __convexEmbeddedClientOptionsBrand?: never;
}

declare const Worker:
  | undefined
  | (new (url: URL, options: { name?: string; type: "module" }) => EmbeddedWorker);

/**
 * The browser client over the dedicated-worker OPFS runtime: the page realm coordinates lifecycle
 * and exposes the client API while the worker owns durable storage and merge execution. The
 * entry binds the bundle the adapter compiled in.
 */
export class BrowserClient extends EmbeddedClient {
  constructor(
    options: ConvexEmbeddedClientOptions,
    bundle: BundleIdentity,
    localModules: LocalModuleMap | undefined,
  ) {
    const authState = new EmbeddedAuthState();
    const remote =
      options.url === undefined
        ? undefined
        : { url: options.url, convexClientHeader: options.convexClientHeader };
    super({
      authState,
      hosted: remote,
      start: async (setup) => {
        let browserSetup: { graphHash: string; reference: string } | undefined;
        if (setup !== undefined) {
          const { reference, graphHash } = stamp(setup);
          if (graphHash !== bundle.moduleGraphHash) {
            throw new Error(
              "Candidate setup does not match the loaded browser module graph. Import it from this application build.",
            );
          }
          browserSetup = { graphHash, reference };
          await validateLocalSetup(browserSetup, localModules, "browser");
        }
        if (typeof Worker === "undefined") {
          throw new Error(
            "ConvexEmbeddedClient browser runtime requires Dedicated Worker support. This browser cannot run @estifanos-sh/convex-embedded/browser.",
          );
        }
        new Opfs().persist();
        const identity: RuntimeIdentity = {
          ...bundle.runtime(browserStorageId()),
          ...(browserSetup === undefined
            ? {}
            : { setupGraphHash: browserSetup.graphHash, setupReference: browserSetup.reference }),
        };
        // Spelled as `new Worker(new URL(...))` so a bundler serving this entry sees the worker.
        const runner = new WorkerRunner(
          () =>
            new Worker(new URL("./browser-embedded.mjs", import.meta.url), {
              name: "convex-embedded",
              type: "module",
            }),
          { identity, remote, setup: browserSetup, storagePath: browserStoragePath() },
          remote === undefined ? undefined : authState,
        );
        return { close: () => runner.close(), runner };
      },
      resetLocalStore: async () => {
        await new Opfs().delete(browserStoragePath());
      },
    });
  }
}
