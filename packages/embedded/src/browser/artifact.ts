import {
  getDefaultContext,
  instantiateNapiModule,
  type NapiModule,
  WASI,
} from "@napi-rs/wasm-runtime";
import { Opfs, type OpfsDebug } from "./opfs";
import { Artifact, type ArtifactModule } from "../storage/artifact";
import { EmbeddedError } from "../lib/error";
import { number, record, text } from "../lib/record";

type BrowserWorker = {
  addEventListener(type: "message", callback: (event: unknown) => void): void;
  addEventListener(type: "error" | "messageerror", callback: (event: unknown) => void): void;
  postMessage(message: unknown): void;
  removeEventListener(type: "message", callback: (event: unknown) => void): void;
  terminate?(): void;
};

/** The worker threads one WASM instance spawned; closing terminates every one still alive. */
export class PthreadRegistry {
  private readonly workers = new Set<BrowserWorker>();

  add(worker: BrowserWorker): void {
    this.workers.add(worker);
  }

  close(): void {
    for (const worker of this.workers) {
      try {
        worker.terminate?.();
      } catch {}
    }
    this.workers.clear();
  }
}

declare const Worker: new (url: URL, options: { name?: string; type: "module" }) => BrowserWorker;
interface WasmCompiledModule {
  readonly __wasmCompiledModule: unique symbol;
}
declare const WebAssembly: {
  Memory: new (options: { initial: number; maximum: number; shared: boolean }) => {
    buffer: ArrayBufferLike;
  };
  compileStreaming?: (source: Promise<Response>) => Promise<WasmCompiledModule>;
};

interface WasmInstance {
  exports: Record<string, unknown>;
}

/** Where the packaged artifact is served from; each omitted location is the package's own. */
export interface WasmSource {
  wasm?: URL;
  memory?: URL;
  worker?: () => BrowserWorker;
}

export interface WasmOpenOptions {
  debug?: OpfsDebug;
  opfs?: Opfs;
  /** The artifact's metadata, when the worker already read it. */
  metadata?: WasmMetadata;
}

/**
 * What the packaged artifact's sidecar declares: the memory it starts with, and the files its
 * store keeps, as suffixes of the storage path.
 */
export interface WasmMetadata {
  readonly initialPages: number;
  readonly files: readonly string[];
}

const MEMORY_HEADROOM_PAGES = 256;
const MAX_MEMORY_PAGES = 8192;
const STDERR_LINES = 8;

/**
 * The packaged WASM store instantiated in this worker. Its pthreads are the threads that
 * instance spawned; they outlive nothing but the artifact. `stderr` is what the instance last
 * wrote there — a Rust panic's message, when there was one — so a trap or a wedge can name its
 * cause.
 */
export class WasmArtifact {
  constructor(
    readonly module: ArtifactModule,
    readonly pthreads: PthreadRegistry,
    private readonly lines: readonly string[],
  ) {}

  get stderr(): string {
    return this.lines.join("\n");
  }

  /** The artifact's metadata sidecar, read before the artifact itself. */
  static async metadata(source: WasmSource = {}): Promise<WasmMetadata> {
    return await fetchPackagedMetadata(
      source.memory ?? new URL("./wasm/memory.json", import.meta.url),
    );
  }

  static async open(source: WasmSource = {}, options: WasmOpenOptions = {}): Promise<WasmArtifact> {
    const pthreads = new PthreadRegistry();
    const lines: string[] = [];
    options.debug?.("worker:wasm:instantiate:start");
    const napiModule = await instantiate(source, pthreads, options, (line) => {
      lines.push(line);
      if (lines.length > STDERR_LINES) lines.shift();
      console.error(line);
    });
    options.debug?.("worker:wasm:instantiate:done");
    return new WasmArtifact(
      Artifact.decode(napiModule.exports, "browser WASM artifact").module,
      pthreads,
      lines,
    );
  }
}

async function instantiate(
  source: WasmSource,
  pthreads: PthreadRegistry,
  { debug, opfs, metadata }: WasmOpenOptions,
  stderr: (line: string) => void,
): Promise<NapiModule> {
  if (record(globalThis)?.crossOriginIsolated !== true) {
    throw new Error(
      "ConvexEmbeddedClient browser storage requires cross-origin isolation. Serve the app with Cross-Origin-Opener-Policy: same-origin and Cross-Origin-Embedder-Policy: require-corp.",
    );
  }
  const context = getDefaultContext();
  const wasi = new WASI({
    version: "preview1",
    printErr: (...args: unknown[]) => stderr(args.map(String).join(" ")),
  });
  const program = await resolveWasmProgram(
    source,
    debug,
    metadata ?? (await WasmArtifact.metadata(source)),
  );
  const initial = Math.min(program.initialPages, MAX_MEMORY_PAGES);
  debug?.("worker:wasm:memory", {
    initial,
    maximum: MAX_MEMORY_PAGES,
    streamed: program.streamed,
  });
  const memory = sharedMemory(initial);
  // The compiled-module brand stands in for `WebAssembly.Module`, which this package does not
  // type; the loader accepts bytes or a compiled module either way.
  const { napiModule } = await instantiateNapiModule(
    program.source as Parameters<typeof instantiateNapiModule>[0],
    {
      asyncWorkPoolSize: 4,
      context,
      onCreateWorker: () => {
        const spawned = source.worker?.() ?? defaultWorker(debug);
        pthreads.add(spawned);
        return spawned;
      },
      reuseWorker: true,
      wasi,
      beforeInit({ instance }: { instance: WasmInstance }) {
        debug?.("worker:wasm:before-init:start");
        for (const name of Object.keys(instance.exports)) {
          if (name.startsWith("__napi_cell__") || name.startsWith("__napi_register__")) {
            debug?.("worker:wasm:napi-register:start", { name });
            const cell = instance.exports[name];
            if (typeof cell === "function") cell();
            debug?.("worker:wasm:napi-register:done", { name });
          }
        }
        debug?.("worker:wasm:before-init:done");
      },
      overwriteImports(importObject: {
        env?: Record<string, unknown>;
        napi?: object;
        emnapi?: object;
      }) {
        importObject.env = {
          ...importObject.env,
          ...importObject.napi,
          ...importObject.emnapi,
          ...(opfs ? opfs.imports(memory) : Opfs.stub()),
          memory,
        };
        return importObject;
      },
    },
  );
  return napiModule;
}

async function resolveWasmProgram(
  source: WasmSource,
  debug: OpfsDebug | undefined,
  { initialPages }: WasmMetadata,
): Promise<{ source: ArrayBuffer | WasmCompiledModule; initialPages: number; streamed: boolean }> {
  const url = source.wasm ?? new URL("./wasm/index.wasm", import.meta.url);
  if (typeof WebAssembly.compileStreaming === "function") {
    try {
      debug?.("worker:wasm:fetch:stream:start");
      const compiled = await WebAssembly.compileStreaming(fetch(url));
      debug?.("worker:wasm:fetch:stream:done");
      return { source: compiled, initialPages, streamed: true };
    } catch (error) {
      debug?.("worker:wasm:fetch:stream:fallback", {
        message: error instanceof Error ? error.message : String(error),
      });
    }
  }
  debug?.("worker:wasm:fetch:buffered:start");
  const response = await fetch(url);
  if (!response.ok) {
    throw new Error(`failed to load browser WASM storage artifact: ${response.status}`);
  }
  const buffered = await response.arrayBuffer();
  debug?.("worker:wasm:fetch:buffered:done", { bytes: buffered.byteLength });
  return { source: buffered, initialPages, streamed: false };
}

function sharedMemory(initial: number): { buffer: ArrayBufferLike } {
  try {
    return new WebAssembly.Memory({ initial, maximum: MAX_MEMORY_PAGES, shared: true });
  } catch (error) {
    throw new EmbeddedError(
      "EMBEDDED_STORAGE",
      "Insufficient memory to start the embedded store on this device. Close other tabs or apps and reload.",
      { cause: error },
    );
  }
}

async function fetchPackagedMetadata(url: URL): Promise<WasmMetadata> {
  const response = await fetch(url);
  if (!response.ok) {
    throw new Error(`failed to load browser WASM memory metadata: ${response.status}`);
  }
  const metadata = record(await response.json());
  const pages = number(metadata?.initialMemoryPages);
  const files = metadata?.files;
  if (
    pages === undefined ||
    !Number.isSafeInteger(pages) ||
    pages <= 0 ||
    pages > MAX_MEMORY_PAGES - MEMORY_HEADROOM_PAGES ||
    !Array.isArray(files) ||
    files[0] !== "" ||
    !files.every((file) => typeof file === "string")
  ) {
    throw new Error("browser WASM memory metadata is invalid");
  }
  return { initialPages: pages + MEMORY_HEADROOM_PAGES, files: files.map(String) };
}

function defaultWorker(debug?: OpfsDebug): BrowserWorker {
  const url = new URL("./thread/browser-worker.mjs", import.meta.url);
  debug?.("worker:wasm:thread:create", { url: url.toString() });
  const worker = new Worker(url, {
    name: "convex-embedded",
    type: "module",
  });
  worker.addEventListener("error", (event) => {
    debug?.("worker:wasm:thread:error", { message: threadEventMessage(event) });
  });
  worker.addEventListener("messageerror", (event) => {
    debug?.("worker:wasm:thread:messageerror", { message: threadEventMessage(event) });
  });
  return worker;
}

function threadEventMessage(event: unknown): string {
  const fields = record(event);
  if (fields?.error instanceof Error) return fields.error.message;
  const message = text(fields?.message);
  return message ? message : "embedded storage worker thread crashed";
}
