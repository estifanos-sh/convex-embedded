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

/** One capability module: its name and where its bytes lie in the placed file. */
export interface ColdModule {
  readonly name: string;
  readonly at: number;
  readonly size: number;
}

/**
 * The capability modules as the engine's module names them: one file placed under its digest,
 * each module's place in it, their slots' table, and the slots' placeholders.
 */
export interface ColdImage extends Placement {
  /** The engine's export of the table whose slots the placeholders, and then the modules, fill. */
  readonly table: string;
  /** The module whose functions fill every slot until its capability module does. */
  readonly placeholders: ArrayBuffer;
  readonly modules: readonly ColdModule[];
}

/**
 * The packaged artifact's compiled module, with the pages of memory it starts with, the ICU module
 * and the cold module beside it, which `tools/build.ts` writes into the module itself as custom sections: a
 * module an application's bundler serves is never inlined as a `data:` URL, which a page's
 * `connect-src` would refuse. It needs nothing the worker's runtime holds, so the owner page
 * compiles it while its worker's script loads and hands it over in the init. The ICU module is
 * placed with the pack under its digest and read from its placed file by a run's first `Intl` call,
 * which compiles it ({@link Untouched}): until then the worker holds none of its bytes. The
 * capability modules, the engine's functions on a capability's paths, are placed the same way, in
 * one file, and each is read by the first call into one of its functions ({@link Cold}).
 */
export class Program {
  static readonly MAX_MEMORY_PAGES = 8192;
  static readonly MEMORY_SECTION = "convex-embedded.memory";
  static readonly ICU_SECTION = "convex-embedded.icu";
  static readonly COLD_SECTION = "convex-embedded.cold";
  static readonly PLACEHOLDERS_SECTION = "convex-embedded.placeholders";
  /** A SHA-256 digest, then the placed file's size and the pages its memory import asks for. */
  private static readonly ICU_SECTION_BYTES = 40;
  /**
   * A SHA-256 digest and the placed file's size; then the slots' table's export name, a length
   * byte and its text; then each module's size and its name the same way, in the file's order.
   */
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
      new URL("./wasm/cold.bin", import.meta.url),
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

  /** The capability modules `module`'s one cold section names, served at `source`, with their one placeholder module. */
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
    const decoder = new TextDecoder();
    let offset = Program.COLD_SECTION_BYTES;
    const label = (): string | undefined => {
      if (offset >= view.byteLength) return undefined;
      const length = view.getUint8(offset);
      if (length === 0 || offset + 1 + length > view.byteLength) return undefined;
      offset += 1 + length;
      return decoder.decode(new Uint8Array(section, offset - length, length));
    };
    const table = label();
    if (table === undefined) return undefined;
    const modules: ColdModule[] = [];
    let at = 0;
    while (offset < view.byteLength) {
      if (offset + 4 > view.byteLength) return undefined;
      const bytes = view.getUint32(offset, true);
      offset += 4;
      const name = label();
      if (name === undefined || bytes === 0) return undefined;
      modules.push({ name, at, size: bytes });
      at += bytes;
    }
    if (at !== size || modules.length === 0) return undefined;
    const digest = new Uint8Array(section, 0, 32);
    return {
      file: `${Hex.encode(digest)}.sec`,
      size,
      source,
      table,
      placeholders: placeholder,
      modules,
    };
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
