import { Opfs, type OpfsDebug } from "./opfs";
import { Artifact, type ArtifactModule } from "../storage/artifact";
import { EmbeddedError } from "../lib/error";
import { record, text } from "../lib/record";
import { WasmAddon } from "./addon";
import { WasmInstance } from "./instance";
import { Threads, type ThreadWorker } from "./threads";
import { Program, type WasmMetadata } from "./program";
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
  /** The artifact's module, when the worker already compiled it. */
  program?: Program;
}

const MAX_MEMORY_PAGES = Program.MAX_MEMORY_PAGES;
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
  static metadata(source: WasmSource = {}): Promise<WasmMetadata> {
    return Program.metadata(source.memory);
  }

  static async open(source: WasmSource = {}, options: WasmOpenOptions = {}): Promise<WasmArtifact> {
    if (record(globalThis)?.crossOriginIsolated !== true) {
      throw new EmbeddedError(
        "EMBEDDED_RUNTIME",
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
    const {
      module: compiled,
      streamed,
      metadata: { initialPages },
    } = await (options.program ?? Program.open(source, debug));
    const initial = Math.min(initialPages, MAX_MEMORY_PAGES);
    debug?.("worker:wasm:memory", {
      initial,
      maximum: MAX_MEMORY_PAGES,
      streamed,
    });
    const memory = sharedMemory(initial);
    let instance: WasmInstance | undefined;
    const threads = new Threads(
      { module: compiled, memory },
      () => source.worker?.() ?? defaultWorker(debug),
      {
        notify: () => instance?.notify(),
        line: stderr,
        trap: (message) => instance?.end(message),
      },
    );
    const raw = await WebAssembly.instantiate(compiled, {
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
    const loaded = WasmInstance.decode(raw, memory, () => lines.join("\n"));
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
