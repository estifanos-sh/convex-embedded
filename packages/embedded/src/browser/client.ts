import { EmbeddedAuthState, EmbeddedClient, stamp, type LocalSetupAction } from "../runtime/client";
import { validateLocalSetup } from "../local/internal";
import { createRuntimeIdentity } from "./identity";
import { requestStoragePersistence, resetBrowserTursoFiles } from "./opfs";
import { BrowserLifecycleRunner } from "./lifecycle";
import type { RuntimeIdentity } from "./protocol";
import type { LocalModuleMap } from "../runtime/runner";
import { browserStoragePath } from "./storage";
import { dedicatedWorker, Workers } from "./workers";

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
export type { ConvexEmbeddedSchema } from "../schema/define";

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

let browserLocalModules: LocalModuleMap | undefined;

/** @internal */
export function setBrowserLocalModules(modules: LocalModuleMap | undefined): void {
  browserLocalModules = modules;
}

/**
 * A browser client backed by the dedicated-worker OPFS runtime.
 *
 * @extends EmbeddedClient
 * @remarks The page realm coordinates lifecycle and exposes the client API while the worker owns
 * durable storage and merge execution.
 * @public
 */
export class ConvexEmbeddedClient extends EmbeddedClient {
  /**
   * Creates a browser client without opening its worker or OPFS store.
   *
   * @param options Browser storage and optional hosted replication settings.
   */
  constructor(options: ConvexEmbeddedClientOptions = {}) {
    const authState = new EmbeddedAuthState();
    let browserSetup: { graphHash: string; reference: string } | undefined;
    const configure = (setup: LocalSetupAction | undefined): void => {
      if (setup === undefined) return;
      const { reference, graphHash } = stamp(setup);
      if (graphHash !== createRuntimeIdentity().moduleGraphHash) {
        throw new Error(
          "Candidate setup does not match the loaded browser module graph. Import it from this application build.",
        );
      }
      browserSetup = { graphHash, reference };
    };
    super({
      authState,
      hosted:
        options.url === undefined
          ? undefined
          : { url: options.url, convexClientHeader: options.convexClientHeader },
      start: async (setup) => {
        configure(setup);
        if (browserSetup !== undefined) {
          await validateLocalSetup(browserSetup, browserLocalModules, "browser");
        }
        dedicatedWorker();
        requestStoragePersistence();
        const storagePath = browserStoragePath();
        const identity: RuntimeIdentity = {
          ...createRuntimeIdentity(),
          ...(browserSetup === undefined
            ? {}
            : {
                setupGraphHash: browserSetup.graphHash,
                setupReference: browserSetup.reference,
              }),
        };
        const remote =
          options.url === undefined
            ? undefined
            : { url: options.url, convexClientHeader: options.convexClientHeader };
        const runtime = new BrowserLifecycleRunner(
          new Workers(
            { identity, remote, setup: browserSetup, storagePath },
            remote === undefined ? undefined : authState,
          ),
          remote !== undefined,
        );
        return { close: () => runtime.close(), runner: runtime };
      },
      resetLocalStore: async () => {
        await resetBrowserTursoFiles(browserStoragePath());
      },
    });
  }
}
