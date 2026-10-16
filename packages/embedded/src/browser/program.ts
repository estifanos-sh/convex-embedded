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

/**
 * The packaged artifact's compiled module with its sidecar. It needs nothing the worker's runtime
 * holds, so the owner page compiles it while its worker's script loads and hands it over in the
 * init.
 */
export class Program {
  static readonly MAX_MEMORY_PAGES = 8192;

  constructor(
    readonly module: WebAssembly.Module,
    readonly metadata: WasmMetadata,
  ) {}

  /**
   * Fetches the sidecar and compiles the module as it streams in. Compiling the response itself is
   * what lets Chromium keep the compiled module beside the response it came from (the shell's
   * precache, or the HTTP cache) and start from it the next time.
   */
  static async open(source: WasmSource = {}, debug?: OpfsDebug): Promise<Program> {
    const metadata = Program.metadata(source.memory);
    metadata.catch(() => undefined);
    debug?.("worker:wasm:fetch:stream:start");
    const module = await WebAssembly.compileStreaming(
      fetch(source.wasm ?? new URL("./wasm/index.wasm", import.meta.url)),
    );
    debug?.("worker:wasm:fetch:stream:done");
    return new Program(module, await metadata);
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
      pages > Program.MAX_MEMORY_PAGES ||
      !Array.isArray(files) ||
      files[0] !== "" ||
      !files.every((file) => typeof file === "string")
    ) {
      throw new EmbeddedError("EMBEDDED_RUNTIME", "browser WASM memory metadata is invalid");
    }
    return { initialPages: pages, files: files.map(String) };
  }
}
