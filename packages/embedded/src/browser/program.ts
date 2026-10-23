import { EmbeddedError } from "../lib/error";
import type { WasmSource } from "./artifact";
import { Icu } from "./icu";
import type { OpfsDebug } from "./opfs";

/** The ICU module, compiled, with the pages of the engine's memory it needs beneath it. */
export interface IcuImage {
  readonly module: WebAssembly.Module;
  readonly pages: number;
}

/**
 * The packaged artifact's compiled module, with the pages of memory it starts with, which
 * `tools/build.ts` writes into the module itself as a custom section: a module an application's
 * bundler serves is never inlined as a `data:` URL, which a page's `connect-src` would refuse. It
 * needs nothing the worker's runtime holds, so the owner page compiles it while its worker's script
 * loads and hands it over in the init.
 */
export class Program {
  static readonly MAX_MEMORY_PAGES = 8192;
  static readonly MEMORY_SECTION = "convex-embedded.memory";

  readonly pages: number;

  constructor(
    readonly module: WebAssembly.Module,
    readonly icu: IcuImage,
  ) {
    const pages = Program.memory(module);
    if (pages === undefined) {
      throw new EmbeddedError(
        "EMBEDDED_RUNTIME",
        `browser WASM module declares no valid ${Program.MEMORY_SECTION} section`,
      );
    }
    this.pages = pages;
  }

  /**
   * Compiles the module as it streams in. Compiling the response itself is what lets Chromium keep
   * the compiled module beside the response it came from (the shell's precache, or the HTTP cache)
   * and start from it the next time.
   */
  static async open(source: WasmSource = {}, debug?: OpfsDebug): Promise<Program> {
    const icu = Program.icu(source.icu);
    icu.catch(() => undefined);
    debug?.("worker:wasm:fetch:stream:start");
    const module = await WebAssembly.compileStreaming(
      fetch(source.wasm ?? new URL("./wasm/index.wasm", import.meta.url)),
    );
    debug?.("worker:wasm:fetch:stream:done");
    return new Program(module, await icu);
  }

  /** The ICU module, compiled from its bytes, which name the memory it needs. */
  static async icu(url?: URL): Promise<IcuImage> {
    const response = await fetch(url ?? new URL("./wasm/icu.wasm", import.meta.url));
    if (!response.ok) {
      throw new EmbeddedError(
        "EMBEDDED_RUNTIME",
        `failed to load browser WASM ICU module: ${response.status}`,
      );
    }
    const bytes = new Uint8Array(await response.arrayBuffer());
    return { module: await WebAssembly.compile(bytes), pages: Icu.minimum(bytes) };
  }

  /** The initial pages `module`'s one memory section declares, a little-endian u32. */
  private static memory(module: WebAssembly.Module): number | undefined {
    const sections = WebAssembly.Module.customSections(module, Program.MEMORY_SECTION);
    const [section] = sections;
    if (sections.length !== 1 || section === undefined || section.byteLength !== 4)
      return undefined;
    const pages = new DataView(section).getUint32(0, true);
    return pages > 0 && pages <= Program.MAX_MEMORY_PAGES ? pages : undefined;
  }
}
