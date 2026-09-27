import { EmbeddedError } from "../lib/error";
import { number, record } from "../lib/record";
import type { WasmSource } from "./artifact";
import type { OpfsDebug } from "./opfs";

/**
 * What the packaged artifact's sidecar declares: the memory it starts with, and the files its
 * store keeps, as suffixes of the storage path.
 */
export interface WasmMetadata {
  readonly initialPages: number;
  readonly files: readonly string[];
}

const MEMORY_HEADROOM_PAGES = 256;

/**
 * The packaged artifact's compiled module with its sidecar, and whether it compiled while it
 * streamed in. It needs nothing the worker's runtime holds, so the owner page compiles it while
 * its worker's script loads and hands it over in the init.
 */
export class Program {
  static readonly MAX_MEMORY_PAGES = 8192;

  constructor(
    readonly module: WebAssembly.Module,
    readonly streamed: boolean,
    readonly metadata: WasmMetadata,
  ) {}

  /** Fetches the sidecar and compiles the module at once, streaming where the browser can. */
  static async open(source: WasmSource = {}, debug?: OpfsDebug): Promise<Program> {
    const metadata = Program.metadata(source.memory);
    metadata.catch(() => undefined);
    const url = source.wasm ?? new URL("./wasm/index.wasm", import.meta.url);
    if (typeof WebAssembly.compileStreaming === "function") {
      try {
        debug?.("worker:wasm:fetch:stream:start");
        const module = await WebAssembly.compileStreaming(fetch(url));
        debug?.("worker:wasm:fetch:stream:done");
        return new Program(module, true, await metadata);
      } catch (error) {
        debug?.("worker:wasm:fetch:stream:fallback", {
          message: error instanceof Error ? error.message : String(error),
        });
      }
    }
    debug?.("worker:wasm:fetch:buffered:start");
    const response = await fetch(url);
    if (!response.ok) {
      throw new EmbeddedError(
        "EMBEDDED_RUNTIME",
        `failed to load browser WASM storage artifact: ${response.status}`,
      );
    }
    const buffered = await response.arrayBuffer();
    debug?.("worker:wasm:fetch:buffered:done", { bytes: buffered.byteLength });
    return new Program(await WebAssembly.compile(buffered), false, await metadata);
  }

  /** The artifact's metadata sidecar. */
  static async metadata(url?: URL): Promise<WasmMetadata> {
    const response = await fetch(url ?? new URL("./wasm/memory.json", import.meta.url));
    if (!response.ok) {
      throw new EmbeddedError(
        "EMBEDDED_RUNTIME",
        `failed to load browser WASM memory metadata: ${response.status}`,
      );
    }
    const metadata = record(await response.json());
    const pages = number(metadata?.initialMemoryPages);
    const files = metadata?.files;
    if (
      pages === undefined ||
      !Number.isSafeInteger(pages) ||
      pages <= 0 ||
      pages > Program.MAX_MEMORY_PAGES - MEMORY_HEADROOM_PAGES ||
      !Array.isArray(files) ||
      files[0] !== "" ||
      !files.every((file) => typeof file === "string")
    ) {
      throw new EmbeddedError("EMBEDDED_RUNTIME", "browser WASM memory metadata is invalid");
    }
    return { initialPages: pages + MEMORY_HEADROOM_PAGES, files: files.map(String) };
  }
}
