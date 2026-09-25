import { Opfs, type OpfsDebug } from "./opfs";
import { Artifact, type ArtifactModule } from "../storage/artifact";
import { EmbeddedError } from "../lib/error";
import { number, record, text } from "../lib/record";
import { WasmAddon } from "./addon";
import { WasmInstance } from "./instance";
import { Threads, type ThreadWorker } from "./threads";
import { Wasi } from "./wasi";

declare const Worker: new (url: URL, options: { name?: string; type: "module" }) => ThreadWorker;

/** Where the packaged artifact is served from; each omitted location is the package's own. */
export interface WasmSource {
  wasm?: URL;
  memory?: URL;
  worker?: () => ThreadWorker;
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
 * The packaged WASM store instantiated in this worker, called through its own exports. Its
 * threads are the workers that instance spawned; they outlive nothing but the artifact. `stderr`
 * is what the instance last wrote there — a Rust panic's message, when there was one — so a trap
 * or a wedge can name its cause.
 */
export class WasmArtifact {
  constructor(
    readonly module: ArtifactModule,
    readonly instance: WasmInstance,
    readonly pthreads: Threads,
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
    if (record(globalThis)?.crossOriginIsolated !== true) {
      throw new Error(
        "ConvexEmbeddedClient browser storage requires cross-origin isolation. Serve the app with Cross-Origin-Opener-Policy: same-origin and Cross-Origin-Embedder-Policy: require-corp.",
      );
    }
    const { debug, opfs } = options;
    const lines: string[] = [];
    const stderr = (line: string) => {
      lines.push(line);
      if (lines.length > STDERR_LINES) lines.shift();
      console.error(line);
    };
    debug?.("worker:wasm:instantiate:start");
    const program = await compile(
      source,
      debug,
      options.metadata ?? (await WasmArtifact.metadata(source)),
    );
    const initial = Math.min(program.initialPages, MAX_MEMORY_PAGES);
    debug?.("worker:wasm:memory", {
      initial,
      maximum: MAX_MEMORY_PAGES,
      streamed: program.streamed,
    });
    const memory = sharedMemory(initial);
    let instance: WasmInstance | undefined;
    const threads = new Threads(
      { module: program.module, memory },
      () => source.worker?.() ?? defaultWorker(debug),
      { notify: () => instance?.notify(), line: stderr },
    );
    const raw = await WebAssembly.instantiate(program.module, {
      env: {
        ...(opfs ? opfs.imports(memory) : Opfs.stub()),
        binding_notify: () => instance?.notify(),
        memory,
      },
      wasi: { "thread-spawn": (start: number) => threads.spawn(start) },
      wasi_snapshot_preview1: new Wasi(memory, (_fd, line) => stderr(line)).imports(),
    });
    const initialize = raw.exports._initialize;
    if (typeof initialize === "function") Reflect.apply(initialize, undefined, []);
    const loaded = WasmInstance.decode(raw, memory);
    instance = loaded;
    loaded.notify();
    debug?.("worker:wasm:instantiate:done");
    const module = Artifact.decode(
      {
        bindingContractId: () => loaded.text(loaded.exports.binding_contract_id()),
        contractId: () => loaded.text(loaded.exports.contract_id()),
        Store: {
          open: (name: string, selectorKey?: string, defaultIdentityKey?: string) =>
            WasmAddon.open(loaded, name, selectorKey, defaultIdentityKey),
        },
      },
      "browser WASM artifact",
    ).module;
    return new WasmArtifact(module, loaded, threads, lines);
  }
}

async function compile(
  source: WasmSource,
  debug: OpfsDebug | undefined,
  { initialPages }: WasmMetadata,
): Promise<{ module: WebAssembly.Module; initialPages: number; streamed: boolean }> {
  const url = source.wasm ?? new URL("./wasm/index.wasm", import.meta.url);
  if (typeof WebAssembly.compileStreaming === "function") {
    try {
      debug?.("worker:wasm:fetch:stream:start");
      const module = await WebAssembly.compileStreaming(fetch(url));
      debug?.("worker:wasm:fetch:stream:done");
      return { module, initialPages, streamed: true };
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
  return { module: await WebAssembly.compile(buffered), initialPages, streamed: false };
}

function sharedMemory(initial: number): WebAssembly.Memory {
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

function defaultWorker(debug?: OpfsDebug): ThreadWorker {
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
