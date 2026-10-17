import { failed, type ConnectionFrame } from "../runtime/connection";
import { Trace, type Attributes } from "../runtime/trace";
import { EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY } from "../contract/wire";
import {
  EmbeddedDefinitionError,
  EmbeddedError,
  errorMessage,
  StorageUnavailableError,
} from "../lib/error";
import { record, text } from "../lib/record";
import { WasmArtifact, type WasmSource } from "./artifact";
import { Recovery } from "./recovery";
import { Opfs, type OpfsDebug } from "./opfs";
import { Program } from "./program";
import { Store } from "../storage/store";
import { BrowserDialer } from "./dialer";
import { BrowserTransfer } from "./transfer";
import { WasmStore } from "./store";
import type { InitRequest, WorkerResponse } from "../worker/protocol";
import { Worker, type WorkerBundle, type WorkerPage } from "../worker/runtime";

/** Where the runtime's store lives, what it runs on, and the page it reports to. */
export interface WorkerStorage {
  page?: WorkerPage;
  /** The deployment's URL, the empty one when the page configured none. */
  deployment: string;
  storagePath: string;
  memoryStoragePath?: string;
  wasm?: WasmSource;
  /** The artifact's module, when the worker started compiling it before this runtime loaded. */
  program?: Promise<Program>;
  /** The store's files, when the worker started acquiring them before this runtime loaded. */
  cell?: WorkerCell;
}

/** A store's OPFS root and the acquisition of its files, `undefined` for a store in memory. */
export interface WorkerCell {
  readonly opfs: Opfs;
  readonly acquired: Promise<void> | undefined;
}

/** What the worker entry starts loading before this runtime's chunk is evaluated. */
export interface WorkerPreload {
  readonly embedded: Promise<typeof import("virtual:convex-embedded")>;
  readonly program: Promise<Program>;
  readonly cell: WorkerCell;
}

/** The `runtime.open` milestone each instance phase marks; `degraded` marks itself. */
const OPEN_EVENT_BY_PHASE: Record<string, string> = {
  degraded: "degraded",
  "worker:opfs:cell:start": "opfs-cell",
  "worker:wasm:load:start": "wasm-load",
  "worker:store:open:start": "store-open",
  "worker:store:setup:start": "store-setup",
};

const STARTING: ConnectionFrame = { local: { status: "starting" } };

/**
 * The browser's worker runtime: the store instance in OPFS on the WASM module, and its candidate
 * setup, each milestone reported on the `runtime.open` span and the page's local connection
 * state. A store OPFS cannot hold opens in memory instead (`durable: false`).
 */
export class BrowserWorker {
  /**
   * The worker the page's init request asks for, over the bundle the adapter compiled in. The
   * store opens while the bundle loads; only its setup waits for the bundle.
   */
  static init(
    request: InitRequest,
    post: (message: WorkerResponse) => void,
    preload: WorkerPreload,
  ): Promise<Worker> {
    const bundle = BrowserWorker.bundle(request, preload.embedded);
    bundle.catch(() => undefined);
    return BrowserWorker.boot(
      {
        page: {
          frame: (frame) => post({ frame, op: "connection" }),
          observed: () => true,
          span: (span) => post({ op: "span", span }),
        },
        program: preload.program,
        cell: preload.cell,
        storagePath: request.storagePath,
        memoryStoragePath: `:memory:${request.storagePath}`,
        deployment: request.remote?.url ?? "",
      },
      bundle,
    );
  }

  private static async bundle(
    request: InitRequest,
    loading: WorkerPreload["embedded"],
  ): Promise<WorkerBundle> {
    let embedded: typeof import("virtual:convex-embedded");
    try {
      embedded = await loading;
    } catch (cause) {
      throw new EmbeddedDefinitionError(
        "ConvexEmbeddedClient requires the @estifanos-sh/convex-embedded Vite or unplugin adapter so the browser worker can load your Convex schema and functions.",
        { cause },
      );
    }
    // The local modules load while the store opens; the runner ingests them once it exists.
    for (const load of Object.values(embedded.localModules ?? {}))
      void load().catch(() => undefined);
    return {
      localModules: embedded.localModules,
      modules: embedded.modules,
      manifest: embedded.embeddedManifest,
      moduleGraphHash: request.identity?.moduleGraphHash,
      storeSchema: embedded.embeddedSchema.runtimeStoreSchema,
    };
  }

  private static async boot(
    options: WorkerStorage,
    loading: Promise<WorkerBundle>,
  ): Promise<Worker> {
    let worker: Worker | undefined;
    const page = () => (worker === undefined ? options.page : worker.page);
    const trace = new Trace("worker", {
      upstream: (span) => page()?.span(span),
      observed: () => page()?.observed() === true,
    });
    const opening = trace.open("runtime.open", { runner: "worker", durable: true });
    let durable = true;
    const progress = (event: { name: string; attributes?: Attributes }): void => {
      opening.event(event.name, event.attributes);
      page()?.frame(STARTING);
    };
    const phase: OpfsDebug = (name, attributes) => {
      if (name === "worker:wasm:thread:error" || name === "worker:wasm:thread:messageerror") {
        worker?.recovery?.crashed();
        page()?.frame(
          failed(text(attributes?.message) ?? "embedded storage worker thread crashed"),
        );
        return;
      }
      if (name === "worker:wasm:memory") {
        opening.set({
          wasm_initial_pages: attributes?.initial,
          wasm_maximum_pages: attributes?.maximum,
        });
        return;
      }
      const event = OPEN_EVENT_BY_PHASE[name];
      if (event === undefined) return;
      progress({ name: event, attributes });
    };
    const opfs = options.cell?.opfs ?? new Opfs();
    opfs.debug = phase;
    const performers = { dialer: new BrowserDialer(), transfer: new BrowserTransfer() };
    let store: Store<WasmStore> | undefined;
    try {
      let storagePath = options.storagePath;
      const program = options.program ?? Program.open(options.wasm, phase);
      if (!storagePath.startsWith(":memory:")) {
        phase("worker:opfs:cell:start");
        try {
          await (options.cell?.acquired ??
            program.then(({ metadata }) => opfs.database(storagePath, metadata.files)));
        } catch (error) {
          if (options.memoryStoragePath === undefined || storageFault(error) !== "unavailable") {
            throw error;
          }
          storagePath = options.memoryStoragePath;
          durable = false;
          opening.set({
            durable,
            storage_check: storageCheck(error),
            storage_error: errorMessage(error),
          });
          phase("degraded", { kind: "memory-storage", error: errorMessage(error) });
        }
      }
      phase("worker:wasm:load:start");
      const wasm = await WasmArtifact.open(options.wasm, {
        debug: phase,
        opfs,
        program: await program,
      });
      phase("worker:store:open:start");
      const opened = new Store(
        await WasmStore.open(
          wasm.module.Store,
          performers.transfer,
          performers.dialer,
          storagePath,
          storagePath,
          EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
        ),
      );
      store = opened;
      progress({ name: "store-setup" });
      const bundle = await loading;
      const runner = await Worker.runner(opened, bundle, trace, options.deployment !== "", () =>
        progress({ name: "store-setup" }),
      );
      opening.event("ready");
      trace.close(opening);
      page()?.frame({ local: { durable, status: "ready" } });
      const threads = wasm;
      worker = new Worker(
        trace,
        options.page,
        runner,
        opened,
        performers,
        () => {
          threads.pthreads.close();
          opfs.close();
        },
        (supervised, abandon) => {
          const recovery = new Recovery(supervised, () => threads.stderr, abandon);
          opened.binding.due((frames) => recovery.changed(frames));
          return recovery;
        },
      );
      return worker;
    } catch (error) {
      opening.event("degraded", {
        kind: storageFault(error) === "corrupt" ? "corrupt" : "failed",
        error: errorMessage(error),
      });
      trace.close(opening, error);
      page()?.frame(failed(error));
      await store?.close().catch(() => undefined);
      opfs.close();
      throw error;
    }
  }
}

const UNAVAILABLE_STORAGE_NAMES = new Set([
  "InvalidStateError",
  "NotAllowedError",
  "NotSupportedError",
  "QuotaExceededError",
  "SecurityError",
  "UnknownError",
]);

/**
 * What a storage open failure says about the store: `unavailable` means this browsing context
 * cannot provide OPFS at all, so a temporary store may stand in; `corrupt` means the path holds
 * bytes no engine store holds. Live-owner contention is neither.
 */
export function storageFault(error: unknown): "unavailable" | "corrupt" | undefined {
  const name = text(record(error)?.name);
  if (
    error instanceof StorageUnavailableError ||
    (name !== undefined && UNAVAILABLE_STORAGE_NAMES.has(name))
  )
    return "unavailable";
  if (error instanceof EmbeddedError && error.code === "EMBEDDED_STORE_INCOMPATIBLE")
    return "corrupt";
  return undefined;
}

/** The OPFS check an `unavailable` fault failed: the API absent, refused, or a DOM error's name. */
export function storageCheck(error: unknown): string {
  if (error instanceof StorageUnavailableError) return error.check;
  return text(record(error)?.name) ?? "unknown";
}
