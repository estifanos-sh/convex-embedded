import { EmbeddedError } from "../lib/error";
import { Hex } from "../lib/digest";
import type { Placement } from "./opfs";
import type { Untouched } from "../../../../docs/spec/runtime/intl.yaml";
import type { Cold } from "../../../../docs/spec/runtime/code.yaml";

/** The ICU module as the engine's module names it: placed under its digest, and its memory's pages. */
export interface IcuImage extends Placement {
  /** The pages of the engine's memory the ICU module needs beneath it. */
  readonly pages: number;
}

/** The cold module as the engine's module names it: placed under its digest, its slots' table, and their placeholders. */
export interface ColdImage extends Placement {
  /** The engine's export of the table whose slots the placeholders, and then the cold functions, fill. */
  readonly table: string;
  /** The module whose functions fill the slots until the cold module does. */
  readonly placeholders: ArrayBuffer;
}

/**
 * The packaged artifact's compiled module, with the pages of memory it starts with, the ICU module
 * and the cold module beside it, which `tools/build.ts` writes into the module itself as custom sections: a
 * module an application's bundler serves is never inlined as a `data:` URL, which a page's
 * `connect-src` would refuse. It needs nothing the worker's runtime holds, so the owner page
 * compiles it while its worker's script loads and hands it over in the init. The ICU module is
 * placed with the pack under its digest and read from its placed file by a run's first `Intl` call,
 * which compiles it ({@link Untouched}): until then the worker holds none of its bytes. The cold
 * module, the engine's functions no trained session runs, is placed the same way and read by the
 * first call into one of them ({@link Cold}).
 */
export class Program {
  static readonly MAX_MEMORY_PAGES = 8192;
  static readonly MEMORY_SECTION = "convex-embedded.memory";
  static readonly ICU_SECTION = "convex-embedded.icu";
  static readonly COLD_SECTION = "convex-embedded.cold";
  static readonly PLACEHOLDERS_SECTION = "convex-embedded.placeholders";
  /** A SHA-256 digest, then the placed file's size and the pages its memory import asks for. */
  private static readonly ICU_SECTION_BYTES = 40;
  /** A SHA-256 digest, then the placed file's size, then the placeholders' table's export name. */
  private static readonly COLD_SECTION_BYTES = 36;

  readonly pages: number;
  readonly icu: IcuImage;
  readonly cold: ColdImage;

  constructor(
    readonly module: WebAssembly.Module,
    icu: URL,
    cold: URL,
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
    const placement = Program.placement(module, cold);
    if (placement === undefined) {
      throw new EmbeddedError(
        "EMBEDDED_RUNTIME",
        `browser WASM module declares no valid ${Program.COLD_SECTION} and ${Program.PLACEHOLDERS_SECTION} sections`,
      );
    }
    this.cold = placement;
  }

  /** The engine's module, the one `handed` settles with or else compiled here. */
  static async open(handed?: Promise<WebAssembly.Module | undefined>): Promise<Program> {
    const module = (await handed) ?? (await Program.compile());
    return new Program(
      module,
      new URL("./wasm/icu.wasm", import.meta.url),
      new URL("./wasm/cold.wasm", import.meta.url),
    );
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

  /** The cold module `module`'s one cold section names, served at `source`, with its one placeholder module. */
  private static placement(module: WebAssembly.Module, source: URL): ColdImage | undefined {
    const sections = WebAssembly.Module.customSections(module, Program.COLD_SECTION);
    const [section] = sections;
    const placeholders = WebAssembly.Module.customSections(module, Program.PLACEHOLDERS_SECTION);
    const [placeholder] = placeholders;
    if (
      sections.length !== 1 ||
      section === undefined ||
      section.byteLength <= Program.COLD_SECTION_BYTES ||
      placeholders.length !== 1 ||
      placeholder === undefined
    )
      return undefined;
    const view = new DataView(section);
    const size = view.getUint32(32, true);
    if (size === 0) return undefined;
    const digest = new Uint8Array(section, 0, 32);
    const table = new TextDecoder().decode(new Uint8Array(section, Program.COLD_SECTION_BYTES));
    return { file: `${Hex.encode(digest)}.sec`, size, source, table, placeholders: placeholder };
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
