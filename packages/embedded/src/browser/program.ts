import { EmbeddedError } from "../lib/error";
import { Hex } from "../lib/digest";
import type { Placement } from "./opfs";
import type { Untouched } from "../../../../docs/spec/runtime/intl.yaml";
import type { Cold } from "../../../../docs/spec/runtime/code.yaml";
import type { Compiled, Paged } from "../../../../docs/spec/runtime/browser.yaml";

/** {@link Compiled} {@link Paged} */
export interface IcuImage extends Placement {
  /** {@link Paged} */
  readonly pages: number;
}

/** {@link Compiled} */
export interface ColdModule {
  readonly name: string;
  readonly at: number;
  readonly size: number;
}

/** {@link Compiled} */
export interface ColdImage extends Placement {
  /** {@link Compiled} */
  readonly table: string;
  /** {@link Compiled} */
  readonly placeholders: ArrayBuffer;
  readonly modules: readonly ColdModule[];
}

/** {@link Compiled} {@link Untouched} {@link Cold} */
export class Program {
  static readonly MAX_MEMORY_PAGES = 8192;
  static readonly MEMORY_SECTION = "convex-embedded.memory";
  static readonly ICU_SECTION = "convex-embedded.icu";
  static readonly COLD_SECTION = "convex-embedded.cold";
  static readonly PLACEHOLDERS_SECTION = "convex-embedded.placeholders";
  /** {@link Compiled} */
  private static readonly ICU_SECTION_BYTES = 40;
  /** {@link Compiled} */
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

  /** {@link Compiled} */
  static async open(handed?: Promise<WebAssembly.Module | undefined>): Promise<Program> {
    const module = (await handed) ?? (await Program.compile());
    return new Program(
      module,
      new URL("./wasm/icu.wasm", import.meta.url),
      new URL("./wasm/cold.bin", import.meta.url),
    );
  }

  /** {@link Compiled} */
  static compile(url = new URL("./wasm/index.wasm", import.meta.url)): Promise<WebAssembly.Module> {
    return WebAssembly.compileStreaming(fetch(url));
  }

  /** {@link Compiled} */
  private static memory(module: WebAssembly.Module): number | undefined {
    const view = Program.section(module, Program.MEMORY_SECTION, 4);
    if (view === undefined) return undefined;
    const pages = view.getUint32(0, true);
    return pages > 0 && pages <= Program.MAX_MEMORY_PAGES ? pages : undefined;
  }

  /** {@link Compiled} */
  private static image(module: WebAssembly.Module, source: URL): IcuImage | undefined {
    const view = Program.section(module, Program.ICU_SECTION, Program.ICU_SECTION_BYTES);
    if (view === undefined) return undefined;
    const size = view.getUint32(32, true);
    const pages = view.getUint32(36, true);
    if (size === 0 || pages === 0 || pages > Program.MAX_MEMORY_PAGES) return undefined;
    const digest = new Uint8Array(view.buffer, view.byteOffset, 32);
    return { file: `${Hex.encode(digest)}.sec`, size, source, pages };
  }

  /** {@link Compiled} */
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
    const decoder = new TextDecoder("utf-8", { ignoreBOM: true });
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
