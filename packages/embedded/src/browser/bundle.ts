import { validateLocalSetup } from "../local/internal";
import type { Debug } from "./debug";
import type { InitRequest, WorkerResponse } from "./protocol";
import type { WorkerOptions } from "./runtime";

type Embedded = typeof import("virtual:convex-embedded");

/** The application's Convex bundle the adapter compiled in: its modules, schema, and manifest. */
export class Bundle {
  private constructor(
    private readonly embedded: Embedded,
    private readonly debug: Debug,
  ) {}

  static async open(debug: Debug): Promise<Bundle> {
    debug.write("worker:bundle:import:start");
    let embedded: Embedded;
    try {
      // Convex refuses to register functions on a page unless this flag is set on its window.
      Reflect.set(globalThis, "__convexAllowFunctionsInBrowser", true);
      embedded = await import("virtual:convex-embedded");
    } catch (cause) {
      throw Object.assign(
        new Error(
          "ConvexEmbeddedClient requires the @estifanos-sh/convex-embedded Vite or unplugin adapter so the browser worker can load your Convex schema and functions.",
        ),
        { cause },
      );
    }
    debug.write("worker:bundle:import:done", { modules: Object.keys(embedded.modules) });
    return new Bundle(embedded, debug);
  }

  /** The worker options a page's init request asks for, once its candidate setup is validated. */
  async options(
    request: InitRequest,
    post: (message: WorkerResponse) => void,
  ): Promise<WorkerOptions> {
    const { embedded } = this;
    const { setup } = request;
    const moduleGraphHash = request.identity?.moduleGraphHash;
    if (setup !== undefined) {
      if (setup.graphHash !== moduleGraphHash) {
        throw new Error("Candidate setup graph identity does not match the worker runtime.");
      }
      await validateLocalSetup(setup, embedded.localModules, "local");
    }
    const { runtimeStoreSchema } = embedded.embeddedSchema;
    const storeSchema =
      setup === undefined
        ? runtimeStoreSchema
        : { ...runtimeStoreSchema, setupHash: `${setup.reference}\u0000${setup.graphHash}` };
    return {
      debug: this.debug,
      localModules: embedded.localModules,
      modules: embedded.modules,
      manifest: embedded.embeddedManifest,
      moduleGraphHash,
      page: {
        frame: (frame) => post({ frame, op: "connection" }),
        observed: () => true,
        settled: (rejected) => post({ op: "settled", rejected }),
        span: (span) => post({ op: "span", span }),
      },
      setup,
      storagePath: request.storagePath,
      temporaryStoragePath: `:memory:${request.storagePath}`,
      storeSchema,
      remote: request.remote !== undefined,
    };
  }
}
