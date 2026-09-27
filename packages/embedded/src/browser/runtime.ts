import type { ConvexModules } from "../runtime/client";
import { failed, type ConnectionFrame } from "../runtime/connection";
import { Trace, type Attributes, type Span } from "../runtime/trace";
import { Setup } from "../storage/setup";
import { EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY } from "../contract/wire";
import { EmbeddedDefinitionError, EmbeddedError, errorMessage } from "../lib/error";
import { LocalRunner, type Runner } from "../runtime/runner";
import type { LocalModuleMap, RuntimeFunctionManifest } from "../runtime/registry";
import type { StoreSchema } from "../storage/types";
import { getTimerTime } from "../lib/time";
import { record, text } from "../lib/record";
import { validateLocalSetup } from "../local/internal";
import { WasmArtifact, type WasmSource } from "./artifact";
import type { Threads } from "./threads";
import type { Recovery } from "./recovery";
import { Opfs, type OpfsDebug } from "./opfs";
import { Program } from "./program";
import { Store } from "../storage/store";
import { WasmStore } from "./store";
import type { InitRequest, WorkerResponse } from "./protocol";
import { WorkerRemote } from "./remote";

/** What the application's bundle gives the runtime: its functions, its schema, and its setup. */
export interface WorkerBundle {
  localModules?: LocalModuleMap;
  modules: ConvexModules;
  manifest?: RuntimeFunctionManifest;
  moduleGraphHash?: string;
  setup?: { graphHash: string; reference: string };
  storeSchema: StoreSchema;
}

/** Where the runtime's store lives, what it runs on, and the page it reports to. */
export interface WorkerStorage {
  page?: WorkerPage;
  remote?: boolean;
  storageWaitNoticeMs?: number;
  storagePath: string;
  temporaryStoragePath?: string;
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

export interface WorkerOptions extends WorkerStorage, WorkerBundle {}

/** What the worker entry starts loading before this runtime's chunk is evaluated. */
export interface WorkerPreload {
  readonly embedded: Promise<typeof import("virtual:convex-embedded")>;
  readonly program: Promise<Program>;
  readonly cell: WorkerCell;
}

/** The page side of the worker: where spans, connection frames, and settlements go. */
export interface WorkerPage {
  span(span: Span): void;
  frame(frame: ConnectionFrame): void;
  settled(rejected: boolean): void;
  /** Whether any page currently listens to spans; unforwarded spans cost nothing. */
  observed(): boolean;
}

const STORAGE_WAIT_NOTICE_MS = 3_000;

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
 * The worker's runtime over one opened store: its runner, its trace, its page, and its remote.
 * `open` runs the store instance and candidate setup, reporting each milestone on the
 * `runtime.open` span and the page's local connection state. The leader attaches its page after
 * the store opens, so the trace reads `page` at each span rather than holding one. `abandoned`
 * is a store instance the recovery gave up on: its threads are gone, so closing skips the store.
 */
export class Worker {
  state: "open" | "abandoned" | "closed" = "open";
  /** The leader term that fences every replication frame this runtime produces. */
  term?: { leader: string; incarnation: string };
  recovery?: Recovery;
  /**
   * Set by the owner of this store instance. Called when a page commit's outcome is unknown: the
   * owner reopens the same store under a new term, which resolves the page against its receipt.
   */
  reopen?: (error: unknown) => void;
  readonly stops = new Map<number, () => void>();
  readonly remote: WorkerRemote;

  constructor(
    readonly trace: Trace,
    public page: WorkerPage | undefined,
    readonly opfs: Opfs,
    readonly runner: Runner,
    readonly store: Store<WasmStore>,
    readonly wasm?: { readonly pthreads: Pick<Threads, "close">; readonly stderr: string },
  ) {
    this.remote = new WorkerRemote(this);
  }

  /**
   * The worker the page's init request asks for, over the bundle the adapter compiled in. The
   * store opens while the bundle loads; only its setup waits for the bundle.
   */
  static init(
    request: InitRequest,
    post: (message: WorkerResponse) => void,
    preload: WorkerPreload,
  ): Promise<Worker> {
    const bundle = Worker.bundle(request, preload.embedded);
    bundle.catch(() => undefined);
    return Worker.boot(
      {
        page: {
          frame: (frame) => post({ frame, op: "connection" }),
          observed: () => true,
          settled: (rejected) => post({ op: "settled", rejected }),
          span: (span) => post({ op: "span", span }),
        },
        program: preload.program,
        cell: preload.cell,
        storagePath: request.storagePath,
        temporaryStoragePath: `:memory:${request.storagePath}`,
        remote: request.remote !== undefined,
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
    const { setup } = request;
    const moduleGraphHash = request.identity?.moduleGraphHash;
    if (setup !== undefined) {
      if (setup.graphHash !== moduleGraphHash) {
        throw new EmbeddedError(
          "EMBEDDED_RUNTIME",
          "Candidate setup graph identity does not match the worker runtime.",
        );
      }
      await validateLocalSetup(setup, embedded.localModules, "local");
    }
    const { runtimeStoreSchema } = embedded.embeddedSchema;
    return {
      localModules: embedded.localModules,
      modules: embedded.modules,
      manifest: embedded.embeddedManifest,
      moduleGraphHash,
      setup,
      storeSchema:
        setup === undefined
          ? runtimeStoreSchema
          : { ...runtimeStoreSchema, setupHash: `${setup.reference}\u0000${setup.graphHash}` },
    };
  }

  static open(options: WorkerOptions): Promise<Worker> {
    return Worker.boot(options, Promise.resolve(options));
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
    const opening = trace.open("runtime.open", { runner: "worker", persistence: "durable" });
    let persistence: "durable" | "temporary" = "durable";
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
          wasm_streamed: attributes?.streamed,
        });
        return;
      }
      const event = OPEN_EVENT_BY_PHASE[name];
      if (event === undefined) return;
      if (attributes?.kind === "temporary-storage") {
        persistence = "temporary";
        opening.set({ persistence });
      }
      progress({ name: event, attributes });
    };
    const openStartedAt = getTimerTime();
    const slowOpenTimer = setTimeout(() => {
      progress({
        name: "degraded",
        attributes: { kind: "slow-open", waited_ms: getTimerTime() - openStartedAt },
      });
    }, options.storageWaitNoticeMs ?? STORAGE_WAIT_NOTICE_MS);
    const opfs = options.cell?.opfs ?? new Opfs();
    opfs.debug = phase;
    let store: Store<WasmStore> | undefined;
    let artifact: WasmArtifact | undefined;
    try {
      let storagePath = options.storagePath;
      const program = options.program ?? Program.open(options.wasm, phase);
      if (!storagePath.startsWith(":memory:")) {
        phase("worker:opfs:cell:start");
        try {
          await (options.cell?.acquired ??
            program.then(({ metadata }) => opfs.database(storagePath, metadata.files)));
        } catch (error) {
          if (options.temporaryStoragePath === undefined || storageFault(error) !== "unavailable") {
            throw error;
          }
          storagePath = options.temporaryStoragePath;
          phase("degraded", { kind: "temporary-storage", error: errorMessage(error) });
        }
      }
      phase("worker:wasm:load:start");
      const wasm = await WasmArtifact.open(options.wasm, {
        debug: phase,
        opfs,
        program: await program,
      });
      artifact = wasm;
      phase("worker:store:open:start");
      const opened = new Store(
        await WasmStore.open(
          wasm.module.Store,
          storagePath,
          storagePath,
          EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
        ),
      );
      store = opened;
      progress({ name: "store-setup" });
      const bundle = await loading;
      const setup = bundle.setup;
      if (setup !== undefined && setup.graphHash !== bundle.moduleGraphHash) {
        throw new EmbeddedError(
          "EMBEDDED_RUNTIME",
          "Candidate setup graph identity does not match the worker runtime.",
        );
      }
      const runner = await new Setup<LocalRunner>(opened, {
        runner: async ({ schema: runnerSchema, mode, remote }) =>
          new LocalRunner(bundle.modules, opened, runnerSchema, {
            deferNotify: (run: () => void) => {
              setTimeout(run, 0);
            },
            localModules: bundle.localModules,
            moduleGraphHash: bundle.moduleGraphHash,
            manifest: bundle.manifest,
            mode,
            remote,
            trace,
          }),
        progress: () => progress({ name: "store-setup" }),
        remote: options.remote === true,
        schema: bundle.storeSchema,
        action:
          setup &&
          (async (setupRunner) => {
            await setupRunner.action(setup.reference, {}, { allowInternal: true, auth: null });
          }),
      }).open();
      clearTimeout(slowOpenTimer);
      opening.event("ready");
      trace.close(opening);
      page()?.frame({ local: { persistence, status: "ready" } });
      worker = new Worker(trace, options.page, opfs, runner, opened, artifact);
      return worker;
    } catch (error) {
      clearTimeout(slowOpenTimer);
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

  get closed(): boolean {
    return this.state === "closed";
  }

  get abandoned(): boolean {
    return this.state === "abandoned";
  }

  /** Marks the store instance dead: nothing is awaited on it again, and `close` skips it. */
  abandon(): void {
    if (this.state === "open") this.state = "abandoned";
  }

  async close(): Promise<void> {
    const abandoned = this.abandoned;
    this.state = "closed";
    this.recovery?.close();
    await this.remote.close(!abandoned);
    for (const stop of this.stops.values()) stop();
    this.stops.clear();
    try {
      if (!abandoned) await this.store.close();
    } finally {
      this.wasm?.pthreads.close();
      this.opfs.close();
    }
  }

  async [Symbol.asyncDispose](): Promise<void> {
    await this.close();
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
 * cannot provide OPFS at all, so a temporary store may stand in; `corrupt` means the file exists
 * but is not a database. Live-owner contention is neither.
 */
export function storageFault(error: unknown): "unavailable" | "corrupt" | undefined {
  const name = text(record(error)?.name);
  const message = errorMessage(error);
  if (
    (name !== undefined && UNAVAILABLE_STORAGE_NAMES.has(name)) ||
    message.includes("requires navigator.storage.getDirectory") ||
    message.includes("storage is unavailable in this browsing context") ||
    message.includes("requires OPFS createSyncAccessHandle support")
  ) {
    return "unavailable";
  }
  if (message.includes("Corrupt database") || message.includes("File is not a database")) {
    return "corrupt";
  }
  return undefined;
}
