import {
  getDefaultContext,
  instantiateNapiModule,
  type NapiModule,
  WASI,
} from "@napi-rs/wasm-runtime";
import { OpfsDirectory, type OpfsDebug } from "./opfs";
import { StorageArtifact, type StorageArtifactModule } from "../storage/artifact";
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

type WasmProgram = ArrayBuffer | Uint8Array | WasmCompiledModule;

interface WasmInstance {
  exports: Record<string, unknown>;
}

export type WasmSource =
  | StorageArtifactModule
  | Promise<StorageArtifactModule>
  | (() => StorageArtifactModule | Promise<StorageArtifactModule>)
  | {
      bytes?: ArrayBuffer | Uint8Array;
      worker?: () => BrowserWorker;
    };

export interface WasmOpenOptions {
  debug?: OpfsDebug;
  opfs?: OpfsDirectory;
}

export class EmbeddedInsufficientMemoryError extends EmbeddedError {
  constructor(cause?: unknown) {
    super(
      "EMBEDDED_STORAGE",
      "Insufficient memory to start the embedded store on this device. Close other tabs or apps and reload.",
      { cause },
    );
    this.name = "EmbeddedInsufficientMemoryError";
  }
}

const MEMORY_HEADROOM_PAGES = 256;
const MAX_MEMORY_PAGES = 8192;

/**
 * The packaged WASM store instantiated in this worker, or a module the caller already holds.
 * Its pthreads are the threads that instance spawned; they outlive nothing but the artifact.
 */
export class WasmArtifact extends StorageArtifact {
  constructor(
    module: StorageArtifactModule,
    readonly pthreads: PthreadRegistry,
  ) {
    super(module);
  }

  static async open(
    source: WasmSource | undefined,
    options: WasmOpenOptions = {},
  ): Promise<WasmArtifact> {
    const pthreads = new PthreadRegistry();
    const bytes = byteSource(source);
    if (bytes === undefined && source !== undefined) {
      const module: unknown = typeof source === "function" ? await source() : await source;
      return new WasmArtifact(
        StorageArtifact.decode(module, "browser WASM artifact").module,
        pthreads,
      );
    }
    options.debug?.("worker:wasm:instantiate:start");
    const napiModule = await instantiate(
      bytes?.bytes,
      bytes?.worker ?? (() => defaultWorker(options.debug)),
      pthreads,
      options,
    );
    options.debug?.("worker:wasm:instantiate:done");
    return new WasmArtifact(
      StorageArtifact.decode(napiModule.exports, "browser WASM artifact").module,
      pthreads,
    );
  }
}

async function instantiate(
  bytes: ArrayBuffer | Uint8Array | undefined,
  worker: () => BrowserWorker,
  pthreads: PthreadRegistry,
  { debug, opfs }: WasmOpenOptions,
): Promise<NapiModule> {
  assertCrossOriginIsolated();
  const context = getDefaultContext();
  const wasi = new WASI({ version: "preview1" });
  const program = await resolveWasmProgram(bytes, debug);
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
        const spawned = worker();
        pthreads.add(spawned);
        return spawned;
      },
      reuseWorker: true,
      wasi,
      beforeInit({ instance }: { instance: WasmInstance }) {
        debug?.("worker:wasm:before-init:start");
        for (const name of Object.keys(instance.exports)) {
          if (name.startsWith("__napi_register__")) {
            debug?.("worker:wasm:napi-register:start", { name });
            const register = instance.exports[name];
            if (typeof register === "function") register();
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
          ...(opfs ? opfs.imports(memory) : OpfsDirectory.stub()),
          memory,
        };
        return importObject;
      },
    },
  );
  return napiModule;
}

async function resolveWasmProgram(
  bytes: ArrayBuffer | Uint8Array | undefined,
  debug: OpfsDebug | undefined,
): Promise<{ source: WasmProgram; initialPages: number; streamed: boolean }> {
  if (bytes !== undefined) {
    const declared = declaredMemoryPages(bytes);
    if (declared === undefined) {
      throw new Error("browser WASM artifact memory import could not be parsed");
    }
    return { source: bytes, initialPages: declared + MEMORY_HEADROOM_PAGES, streamed: false };
  }
  const url = new URL("./wasm/index.wasm", import.meta.url);
  const initialPages = await fetchPackagedMemoryPages();
  if (typeof WebAssembly.compileStreaming === "function") {
    try {
      debug?.("worker:wasm:fetch:stream:start");
      const source = await WebAssembly.compileStreaming(fetch(url));
      debug?.("worker:wasm:fetch:stream:done");
      return { source, initialPages, streamed: true };
    } catch (error) {
      debug?.("worker:wasm:fetch:stream:fallback", {
        message: error instanceof Error ? error.message : String(error),
      });
    }
  }
  debug?.("worker:wasm:fetch:buffered:start");
  const buffered = await fetchPackagedWasm(url);
  debug?.("worker:wasm:fetch:buffered:done", { bytes: buffered.byteLength });
  return { source: buffered, initialPages, streamed: false };
}

function sharedMemory(initial: number): { buffer: ArrayBufferLike } {
  try {
    return new WebAssembly.Memory({ initial, maximum: MAX_MEMORY_PAGES, shared: true });
  } catch (error) {
    throw new EmbeddedInsufficientMemoryError(error);
  }
}

const IMPORT_KIND_FUNCTION = 0x00;
const IMPORT_KIND_TABLE = 0x01;
const IMPORT_KIND_MEMORY = 0x02;
const IMPORT_KIND_GLOBAL = 0x03;

function declaredMemoryPages(wasm: ArrayBuffer | Uint8Array): number | undefined {
  try {
    const bytes = wasm instanceof Uint8Array ? wasm : new Uint8Array(wasm);
    if (bytes.length < 8) return undefined;
    let offset = 8;
    const leb = (): number => {
      let result = 0;
      let shift = 0;
      while (true) {
        const byte = bytes[offset];
        if (byte === undefined) throw new Error("truncated wasm");
        offset += 1;
        result |= (byte & 0x7f) << shift;
        if ((byte & 0x80) === 0) return result >>> 0;
        shift += 7;
      }
    };
    const skipName = (): void => {
      const length = leb();
      offset += length;
    };
    while (offset < bytes.length) {
      const sectionId = bytes[offset];
      offset += 1;
      const sectionSize = leb();
      const sectionEnd = offset + sectionSize;
      if (sectionId !== 2) {
        offset = sectionEnd;
        continue;
      }
      const importCount = leb();
      for (let i = 0; i < importCount; i += 1) {
        skipName();
        skipName();
        const kind = bytes[offset];
        offset += 1;
        switch (kind) {
          case IMPORT_KIND_FUNCTION:
            leb();
            break;
          case IMPORT_KIND_TABLE:
            offset += 1;
            skipLimits(leb);
            break;
          case IMPORT_KIND_MEMORY: {
            const flags = leb();
            const min = leb();
            if (flags & 0x01) leb();
            return min;
          }
          case IMPORT_KIND_GLOBAL:
            offset += 2;
            break;
          default:
            return undefined;
        }
      }
      return undefined;
    }
    return undefined;
  } catch {
    return undefined;
  }
}

function skipLimits(leb: () => number): void {
  const flags = leb();
  leb();
  if (flags & 0x01) leb();
}

function assertCrossOriginIsolated(): void {
  if (record(globalThis)?.crossOriginIsolated === true) return;
  throw new Error(
    "ConvexEmbeddedClient browser storage requires cross-origin isolation. Serve the app with Cross-Origin-Opener-Policy: same-origin and Cross-Origin-Embedder-Policy: require-corp.",
  );
}

async function fetchPackagedWasm(url: URL): Promise<ArrayBuffer> {
  const response = await fetch(url);
  if (!response.ok) {
    throw new Error(`failed to load browser WASM storage artifact: ${response.status}`);
  }
  return response.arrayBuffer();
}

async function fetchPackagedMemoryPages(): Promise<number> {
  const response = await fetch(new URL("./wasm/memory.json", import.meta.url));
  if (!response.ok) {
    throw new Error(`failed to load browser WASM memory metadata: ${response.status}`);
  }
  const pages = number(record(await response.json())?.initialMemoryPages);
  if (
    pages === undefined ||
    !Number.isSafeInteger(pages) ||
    pages <= 0 ||
    pages > MAX_MEMORY_PAGES - MEMORY_HEADROOM_PAGES
  ) {
    throw new Error("browser WASM memory metadata is invalid");
  }
  return pages + MEMORY_HEADROOM_PAGES;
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

function byteSource(
  source: WasmSource | undefined,
): { bytes?: ArrayBuffer | Uint8Array; worker?: () => BrowserWorker } | undefined {
  return source && typeof source === "object" && ("bytes" in source || "worker" in source)
    ? source
    : undefined;
}
