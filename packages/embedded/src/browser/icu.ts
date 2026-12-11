import { EmbeddedError } from "../lib/error";
import type { Opfs } from "./opfs";
import type { Program } from "./program";
import type { Wasi } from "./wasi";
import type { Untouched } from "../../../../docs/spec/runtime/intl.yaml";
import type { Paged } from "../../../../docs/spec/runtime/browser.yaml";

const NOSYS = 52;

/** {@link Paged} {@link Untouched} */
export class Icu {
  private instance: WebAssembly.Instance | undefined;
  private engine: WebAssembly.Exports | undefined;

  constructor(
    private readonly program: Pick<Program, "icu">,
    private readonly opfs: Pick<Opfs, "bytes">,
    private readonly memory: WebAssembly.Memory,
    private readonly wasi: Wasi,
  ) {}

  /** {@link Paged} */
  imports(engine: WebAssembly.Module): Record<string, (...args: never[]) => unknown> {
    const imports: Record<string, (...args: never[]) => unknown> = {};
    for (const { module, name, kind } of WebAssembly.Module.imports(engine)) {
      if (module !== "icu" || kind !== "function") continue;
      imports[name] = (...args: never[]) => Reflect.apply(this.export(name), undefined, args);
    }
    return imports;
  }

  /** {@link Paged} */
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
    const compiled = new WebAssembly.Module(this.opfs.bytes(this.program.icu.file));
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
