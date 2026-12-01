import { EmbeddedError } from "../lib/error";
import { Hex } from "../lib/digest";
import type { Placement } from "./opfs";
import type { Untouched } from "../../../../docs/spec/runtime/intl.yaml";

/** The ICU module as the engine's module names it: placed under its digest, and its memory's pages. */
export interface IcuImage extends Placement {
  /** The pages of the engine's memory the ICU module needs beneath it. */
  readonly pages: number;
}

/**
 * The packaged artifact's compiled module, with the pages of memory it starts with and the ICU
 * module beside it, which `tools/build.ts` writes into the module itself as custom sections: a
 * module an application's bundler serves is never inlined as a `data:` URL, which a page's
 * `connect-src` would refuse. It needs nothing the worker's runtime holds, so the owner page
 * compiles it while its worker's script loads and hands it over in the init. The ICU module is
 * placed with the pack under its digest and read from its placed file by a run's first `Intl` call,
 * which compiles it ({@link Untouched}): until then the worker holds none of its bytes.
 */
export class Program {
  static readonly MAX_MEMORY_PAGES = 8192;
  static readonly MEMORY_SECTION = "convex-embedded.memory";
  static readonly ICU_SECTION = "convex-embedded.icu";
  /** A SHA-256 digest, then the placed file's size and the pages its memory import asks for. */
  private static readonly ICU_SECTION_BYTES = 40;

  readonly pages: number;
  readonly icu: IcuImage;

  constructor(
    readonly module: WebAssembly.Module,
    icu: URL,
  ) {
    const pages = Program.memory(module);
    if (pages === undefined) {
      throw new EmbeddedError(
        "EMBEDDED_RUNTIME",
        `browser WASM module declares no valid ${Program.MEMORY_SECTION} section`,
      );
    }
    this.pages = pages;
    const image = Program.image(module, icu);
    if (image === undefined) {
      throw new EmbeddedError(
        "EMBEDDED_RUNTIME",
        `browser WASM module declares no valid ${Program.ICU_SECTION} section`,
      );
    }
    this.icu = image;
  }

  /** The engine's module, the one `handed` settles with or else compiled here. */
  static async open(handed?: Promise<WebAssembly.Module | undefined>): Promise<Program> {
    const module = (await handed) ?? (await Program.compile());
    return new Program(module, new URL("./wasm/icu.wasm", import.meta.url));
  }

  /**
   * The engine's module, compiled as it streams in. Compiling the response itself is what lets
   * Chromium keep the compiled module beside the response it came from (the shell's precache, or
   * the HTTP cache) and start from it the next time.
   */
  static compile(url = new URL("./wasm/index.wasm", import.meta.url)): Promise<WebAssembly.Module> {
    return WebAssembly.compileStreaming(fetch(url));
  }

  /** The initial pages `module`'s one memory section declares, a little-endian u32. */
  private static memory(module: WebAssembly.Module): number | undefined {
    const view = Program.section(module, Program.MEMORY_SECTION, 4);
    if (view === undefined) return undefined;
    const pages = view.getUint32(0, true);
    return pages > 0 && pages <= Program.MAX_MEMORY_PAGES ? pages : undefined;
  }

  /** The ICU module `module`'s one ICU section names, served at `source`. */
  private static image(module: WebAssembly.Module, source: URL): IcuImage | undefined {
    const view = Program.section(module, Program.ICU_SECTION, Program.ICU_SECTION_BYTES);
    if (view === undefined) return undefined;
    const size = view.getUint32(32, true);
    const pages = view.getUint32(36, true);
    if (size === 0 || pages === 0 || pages > Program.MAX_MEMORY_PAGES) return undefined;
    const digest = new Uint8Array(view.buffer, view.byteOffset, 32);
    return { file: `${Hex.encode(digest)}.sec`, size, source, pages };
  }

  private static section(
    module: WebAssembly.Module,
    name: string,
    length: number,
  ): DataView | undefined {
    const sections = WebAssembly.Module.customSections(module, name);
    const [section] = sections;
    if (sections.length !== 1 || section === undefined || section.byteLength !== length)
      return undefined;
    return new DataView(section);
  }
}
