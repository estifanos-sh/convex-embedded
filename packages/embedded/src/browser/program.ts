import { EmbeddedError } from "../lib/error";
import { Icu } from "./icu";
import type { Untouched } from "../../../../docs/spec/runtime/intl.yaml";

/** The ICU module as its bytes until its first read compiles it, the bytes then dropped. */
type IcuState =
  | { readonly kind: "bytes"; readonly bytes: Uint8Array<ArrayBuffer> }
  | { readonly kind: "compiled"; readonly module: WebAssembly.Module };

/**
 * The packaged artifact's compiled module, with the pages of memory it starts with, which
 * `tools/build.ts` writes into the module itself as a custom section: a module an application's
 * bundler serves is never inlined as a `data:` URL, which a page's `connect-src` would refuse. It
 * needs nothing the worker's runtime holds, so the owner page compiles it while its worker's script
 * loads and hands it over in the init. The ICU module beside it stays bytes until a run's first
 * `Intl` call compiles it ({@link Untouched}): compiled, V8 holds it at about 2.4 MiB more than its
 * 1.4 MB of bytes.
 */
export class Program {
  static readonly MAX_MEMORY_PAGES = 8192;
  static readonly MEMORY_SECTION = "convex-embedded.memory";

  readonly pages: number;
  /** The pages of the engine's memory the ICU module needs beneath it. */
  readonly icuPages: number;
  private state: IcuState;

  constructor(
    readonly module: WebAssembly.Module,
    icu: Uint8Array<ArrayBuffer>,
  ) {
    this.icuPages = Icu.minimum(icu);
    this.state = { kind: "bytes", bytes: icu };
    const pages = Program.memory(module);
    if (pages === undefined) {
      throw new EmbeddedError(
        "EMBEDDED_RUNTIME",
        `browser WASM module declares no valid ${Program.MEMORY_SECTION} section`,
      );
    }
    this.pages = pages;
  }

  /** The ICU module, compiled from its bytes on this first read, which a worker alone reads. */
  get icu(): WebAssembly.Module {
    if (this.state.kind === "compiled") return this.state.module;
    const module = new WebAssembly.Module(this.state.bytes);
    this.state = { kind: "compiled", module };
    return module;
  }

  /**
   * The engine's module, the one `handed` settles with or else compiled here, with ICU's bytes,
   * fetched meanwhile.
   */
  static async open(handed?: Promise<WebAssembly.Module | undefined>): Promise<Program> {
    const icu = Program.bytes(new URL("./wasm/icu.wasm", import.meta.url));
    icu.catch(() => undefined);
    const module = (await handed) ?? (await Program.compile());
    return new Program(module, await icu);
  }

  /**
   * The engine's module, compiled as it streams in. Compiling the response itself is what lets
   * Chromium keep the compiled module beside the response it came from (the shell's precache, or
   * the HTTP cache) and start from it the next time.
   */
  static compile(url = new URL("./wasm/index.wasm", import.meta.url)): Promise<WebAssembly.Module> {
    return WebAssembly.compileStreaming(fetch(url));
  }

  /** A packaged file's bytes. */
  static async bytes(url: URL): Promise<Uint8Array<ArrayBuffer>> {
    const response = await fetch(url);
    if (!response.ok) {
      throw new EmbeddedError(
        "EMBEDDED_RUNTIME",
        `failed to load browser WASM module ${url.pathname}: ${response.status}`,
      );
    }
    return new Uint8Array(await response.arrayBuffer());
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
