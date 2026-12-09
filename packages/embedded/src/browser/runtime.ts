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
import { WasmArtifact } from "./artifact";
import { Opfs, type OpfsDebug, type Placement } from "./opfs";
import { Program } from "./program";
import { BrowserDialer } from "./dialer";
import { BrowserTransfer } from "./transfer";
import { NativeStore } from "../storage/native";
import { BrowserSlot } from "./slot";
import { PrimedDialer } from "../worker/dialer";
import type { InitRequest, RemoteInit, WorkerResponse } from "../worker/protocol";
import { Worker, type WorkerBundle, type WorkerPage } from "../worker/runtime";
import { Signal } from "../lib/signal";
import type { DownAtStart } from "../../../../docs/spec/sync/driver.yaml";
import type { Labeled } from "../../../../docs/spec/sync/keys.yaml";
import type { Cold } from "../../../../docs/spec/runtime/code.yaml";
import { record, text } from "../lib/record";

/** Where the runtime's store lives, what it runs on, and the page it reports to. */
export interface WorkerStorage {
  page?: WorkerPage;
  /** The deployment the page replicates with, dialed early only while its hint is up ({@link DownAtStart}). */
  remote?: RemoteInit;
  storagePath: string;
  /** The artifact's module, which the worker started compiling before this runtime loaded. */
  program: Promise<Program>;
  /** The store's files, which the worker started acquiring before this runtime loaded. */
  cell: WorkerCell;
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

const STARTING: ConnectionFrame = { local: { status: "unopened" } };

/**
 * The browser's worker runtime: the store instance in OPFS on the WASM module, and its candidate
 * setup, each milestone reported on the `runtime.open` span and the page's local connection
 * state. A browsing context without OPFS is refused `EMBEDDED_UNSUPPORTED`, naming the check it
 * failed: the store is durable or it does not open.
 */
export class BrowserWorker {
  /**
   * The worker the page's init request asks for, over the bundle the adapter compiled in. The
   * module instantiates while the bundle loads; the store opens once the bundle's pack and the
   * engine's own files are placed, so the first cold call finds its module ({@link Cold}).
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
        ...(request.remote === undefined ? {} : { remote: request.remote }),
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
      moduleGraphHash: request.identity?.moduleGraphHash,
      storeSchema: () => Promise.resolve(embedded.embeddedSchema.runtimeStoreSchema),
    };
  }

  private static async boot(
    options: WorkerStorage,
    loading: Promise<BrowserBundle>,
  ): Promise<Worker> {
    const pages = new Signal<WorkerPage | undefined>(options.page);
    const page = () => pages.get();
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
    const opfs = options.cell.opfs;
    opfs.debug = phase;
    const { remote } = options;
    const performers = {
      dialer: new PrimedDialer(new BrowserDialer()),
      transfer: new BrowserTransfer(),
    };
    let store: NativeStore | undefined;
    let installing: Promise<void> | undefined;
    try {
      const { storagePath } = options;
      const program = options.program;
      phase("worker:opfs:cell:start");
      try {
        await options.cell.acquired;
      } catch (error) {
        if (error instanceof StorageUnavailableError) opening.set({ storage_check: error.check });
        throw error;
      }
      phase("worker:wasm:load:start");
      const placed = await program;
      const wasm = await WasmArtifact.open({ debug: phase, opfs, program: placed });
      installing = loading.then((bundle) =>
        opfs.install(options.storagePath, [...bundle.pack, placed.icu, placed.cold], wasm.instance),
      );
      installing.catch(() => undefined);
      await installing;
      const dialed =
        remote === undefined || remote.offline === true
          ? undefined
          : wasm.artifact.dial(remote.url, remote.convexClientHeader);
      if (dialed !== undefined)
        performers.dialer.prime(dialed.url, { "Convex-Client": dialed.header });
      phase("worker:store:open:start");
      const opened = await NativeStore.open(
        wasm.artifact.module.Store,
        storagePath,
        new BrowserSlot(storagePath),
        browserLabel(),
        storagePath,
        EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
        wasm.artifact.module.Endpoint,
      );
      store = opened;
      wasm.instance.watch((error) => opened.fail(error));
      progress({ name: "store-setup" });
      const bundle = await loading;
      const runner = await Worker.runner(opened, bundle, trace, remote !== undefined, () =>
        progress({ name: "store-setup" }),
      );
      opening.event("ready");
      trace.close(opening);
      page()?.frame({ local: { status: "ready" } });
      return new Worker(trace, pages, runner, opened, performers, () => opfs.close());
    } catch (thrown) {
      const error =
        thrown instanceof EmbeddedError
          ? thrown
          : new EmbeddedError("EMBEDDED_RUNTIME", errorMessage(thrown), { cause: thrown });
      opening.event("degraded", {
        kind:
          error.code === "EMBEDDED_STORE_INCOMPATIBLE" || error.code === "EMBEDDED_STORE_ENDED"
            ? "corrupt"
            : "failed",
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

/**
 * The browser's label of this device ({@link Labeled}): its brand and platform from the user-agent
 * client hints where the browser gives them, the brand Chromium names itself beside its real one
 * passed over, and a bare "Browser" where it gives none.
 */
function browserLabel(): string {
  const hints: unknown = Reflect.get(navigator, "userAgentData");
  const platform = record(hints)?.platform;
  const brands = record(hints)?.brands;
  const named = Array.isArray(brands)
    ? brands
        .map((each: unknown) => text(record(each)?.brand))
        .filter((brand) => brand !== undefined && !/not.?a.?brand|chromium/i.test(brand))
    : [];
  const brand = named[0] ?? "Browser";
  return typeof platform === "string" && platform !== "" ? `${brand} on ${platform}` : brand;
}
