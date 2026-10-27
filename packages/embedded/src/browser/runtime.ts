import { ICU_DATA } from "../lib/icu";
import { failed, type ConnectionFrame } from "../client/connection";
import { Trace, type Attributes } from "../client/trace";
import { EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY } from "../contract/wire";
import {
  EmbeddedDefinitionError,
  EmbeddedError,
  errorMessage,
  StorageUnavailableError,
} from "../lib/error";
import { WasmArtifact, type WasmSource } from "./artifact";
import { Opfs, type OpfsDebug, type Placement } from "./opfs";
import { Program } from "./program";
import { BrowserDialer } from "./dialer";
import { BrowserTransfer } from "./transfer";
import { NativeStore } from "../storage/native";
import type { InitRequest, WorkerResponse } from "../worker/protocol";
import { Worker, type WorkerBundle, type WorkerPage } from "../worker/runtime";

/** Where the runtime's store lives, what it runs on, and the page it reports to. */
export interface WorkerStorage {
  page?: WorkerPage;
  /** The deployment's URL, the empty one when the page configured none. */
  deployment: string;
  /**
   * The page's network hint was down as it started the worker, so the worker dials nothing early:
   * a dial the network cannot carry holds the core's first connect behind it once the network
   * returns (docs/laws/settlement.md).
   */
  offline?: boolean;
  storagePath: string;
  wasm?: WasmSource;
  /** The artifact's module, when the worker started compiling it before this runtime loaded. */
  program?: Promise<Program>;
  /** The store's files, when the worker started acquiring them before this runtime loaded. */
  cell?: WorkerCell;
}

/** A store's OPFS root and the acquisition of its files. */
export interface WorkerCell {
  readonly opfs: Opfs;
  readonly acquired: Promise<void>;
}

/** The bundle a browser's worker runs, with the device pack's files it places before it installs. */
interface BrowserBundle extends WorkerBundle {
  readonly pack: readonly Placement[];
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
 * state. A browsing context without OPFS is refused `EMBEDDED_UNSUPPORTED`, naming the check it
 * failed: the store is durable or it does not open.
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
        deployment: request.remote?.url ?? "",
        offline: request.remote?.offline === true,
      },
      bundle,
    );
  }

  private static async bundle(
    request: InitRequest,
    loading: WorkerPreload["embedded"],
  ): Promise<BrowserBundle> {
    let embedded: typeof import("virtual:convex-embedded");
    try {
      embedded = await loading;
    } catch (cause) {
      throw new EmbeddedDefinitionError(
        "ConvexEmbeddedClient requires the @estifanos-sh/convex-embedded Vite or unplugin adapter so the browser worker can load your Convex schema and functions.",
        { cause },
      );
    }
    return {
      pack: [
        {
          file: ICU_DATA.file,
          size: ICU_DATA.size,
          source: new URL("./icu/icu.dat", import.meta.url),
        },
        ...Object.entries(embedded.pack.files).map(([file, { size, url }]) => {
          if (url === undefined) {
            throw new EmbeddedDefinitionError(
              `The device pack's file ${file} has no URL to place it from.`,
            );
          }
          return { file, size, source: new URL(url, import.meta.url) };
        }),
      ],
      root: embedded.pack.root,
      ...(embedded.pack.key === undefined ? {} : { key: embedded.pack.key }),
      manifest: embedded.embeddedManifest,
      moduleGraphHash: request.identity?.moduleGraphHash,
      storeSchema: embedded.embeddedSchema.runtimeStoreSchema,
    };
  }

  private static async boot(
    options: WorkerStorage,
    loading: Promise<BrowserBundle>,
  ): Promise<Worker> {
    let worker: Worker | undefined;
    const page = () => (worker === undefined ? options.page : worker.page);
    const trace = new Trace("worker", {
      upstream: (span) => page()?.span(span),
      observed: () => page()?.observed() === true,
    });
    const opening = trace.open("runtime.open", { runner: "worker" });
    const progress = (event: { name: string; attributes?: Attributes }): void => {
      opening.event(event.name, event.attributes);
      page()?.frame(STARTING);
    };
    const phase: OpfsDebug = (name, attributes) => {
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
    let store: NativeStore | undefined;
    let installing: Promise<void> | undefined;
    try {
      const { storagePath } = options;
      const program = options.program ?? Program.open(options.wasm, phase);
      phase("worker:opfs:cell:start");
      try {
        await (options.cell?.acquired ?? opfs.database(storagePath));
      } catch (error) {
        if (error instanceof StorageUnavailableError) opening.set({ storage_check: error.check });
        throw error;
      }
      phase("worker:wasm:load:start");
      const wasm = await WasmArtifact.open(options.wasm, {
        debug: phase,
        opfs,
        program: await program,
      });
      const sync =
        options.deployment === "" || options.offline === true
          ? undefined
          : wasm.sync(options.deployment);
      if (sync !== undefined) performers.dialer.prime(sync);
      installing = loading.then((bundle) =>
        opfs.install(options.storagePath, bundle.pack, wasm.instance),
      );
      installing.catch(() => undefined);
      phase("worker:store:open:start");
      const opened = await NativeStore.open(
        wasm.module.Store,
        performers.transfer,
        performers.dialer,
        storagePath,
        storagePath,
        EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
      );
      store = opened;
      wasm.instance.watch((error) => opened.fail(error));
      progress({ name: "store-setup" });
      const bundle = await loading;
      await installing;
      const runner = await Worker.runner(opened, bundle, trace, options.deployment !== "", () =>
        progress({ name: "store-setup" }),
      );
      opening.event("ready");
      trace.close(opening);
      page()?.frame({ local: { status: "ready" } });
      worker = new Worker(trace, options.page, runner, opened, performers, () => opfs.close());
      return worker;
    } catch (thrown) {
      const error =
        thrown instanceof EmbeddedError
          ? thrown
          : new EmbeddedError("EMBEDDED_RUNTIME", errorMessage(thrown), { cause: thrown });
      opening.event("degraded", {
        kind: error.code === "EMBEDDED_STORE_INCOMPATIBLE" ? "corrupt" : "failed",
        error: errorMessage(error),
      });
      trace.close(opening, error);
      page()?.frame(failed(error));
      await store?.close().catch(() => undefined);
      await installing?.catch(() => undefined);
      opfs.close();
      throw error;
    }
  }
}
