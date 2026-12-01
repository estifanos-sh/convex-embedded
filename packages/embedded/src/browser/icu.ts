import { EmbeddedError } from "../lib/error";
import type { Program } from "./program";
import type { Wasi } from "./wasi";
import type { Untouched } from "../../../../docs/spec/runtime/intl.yaml";

const NOSYS = 52;
const IMPORT_SECTION = 2;
const MEMORY = 2;

/**
 * ICU4C as the module of its own `tools/build.ts wasm` builds: it imports
 * the engine's memory and `convex_icu_read` from it, and the engine imports the ICU4C C API it exports, so
 * the module is compiled and instantiated by the first call into it, and no sooner, over pages the
 * memory held for it from its creation ({@link Untouched}).
 */
export class Icu {
  private instance: WebAssembly.Instance | undefined;
  private engine: WebAssembly.Exports | undefined;

  constructor(
    private readonly program: Pick<Program, "icu">,
    private readonly memory: WebAssembly.Memory,
    private readonly wasi: Wasi,
  ) {}

  /** The pages the module's memory import asks for, read from its import section. */
  static minimum(bytes: Uint8Array): number {
    let at = 8;
    const leb = (): number => {
      let value = 0;
      for (let shift = 0; ; shift += 7) {
        const byte = bytes[at++] ?? 0;
        value += (byte & 0x7f) * 2 ** shift;
        if ((byte & 0x80) === 0) return value;
      }
    };
    const name = (): void => {
      // `at += leb()` would add the length to `at` as it stood before `leb` read past it.
      const length = leb();
      at += length;
    };
    while (at < bytes.length) {
      const id = bytes[at++];
      const size = leb();
      if (id !== IMPORT_SECTION) {
        at += size;
        continue;
      }
      for (let count = leb(); count > 0; count -= 1) {
        name();
        name();
        const kind = bytes[at++];
        if (kind === 0) leb();
        else if (kind === 1 || kind === MEMORY) {
          if (kind === 1) at += 1;
          const flags = bytes[at++] ?? 0;
          const minimum = leb();
          if ((flags & 1) !== 0) leb();
          if (kind === MEMORY) return minimum;
        } else at += 2;
      }
    }
    throw new EmbeddedError("EMBEDDED_RUNTIME", "the ICU module imports no memory");
  }

  /** What the engine imports as the `icu` module: each function forwards to the module's export. */
  imports(engine: WebAssembly.Module): Record<string, (...args: never[]) => unknown> {
    const imports: Record<string, (...args: never[]) => unknown> = {};
    for (const { module, name, kind } of WebAssembly.Module.imports(engine)) {
      if (module !== "icu" || kind !== "function") continue;
      imports[name] = (...args: never[]) => Reflect.apply(this.export(name), undefined, args);
    }
    return imports;
  }

  /** The engine's exports, which hold `convex_icu_read`, once it is instantiated. */
  attach(engine: WebAssembly.Exports): void {
    this.engine = engine;
  }

  private export(name: string): Function {
    this.instance ??= this.open();
    const found = this.instance.exports[name];
    if (typeof found !== "function")
      throw new EmbeddedError("EMBEDDED_RUNTIME", `the ICU module exports no ${name}`);
    return found;
  }

  private open(): WebAssembly.Instance {
    const read = this.engine?.convex_icu_read;
    if (typeof read !== "function")
      throw new EmbeddedError("EMBEDDED_RUNTIME", "the engine exports no convex_icu_read");
    const compiled = this.program.icu;
    const wasi: WebAssembly.ModuleImports = {};
    const own = this.wasi.imports();
    for (const { module, name } of WebAssembly.Module.imports(compiled)) {
      if (module === "wasi_snapshot_preview1") wasi[name] = own[name] ?? (() => NOSYS);
    }
    const instance = new WebAssembly.Instance(compiled, {
      env: { memory: this.memory, convex_icu_read: read },
      wasi_snapshot_preview1: wasi,
    });
    const initialize = instance.exports._initialize;
    if (typeof initialize === "function") Reflect.apply(initialize, undefined, []);
    return instance;
  }
}
