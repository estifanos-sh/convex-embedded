import type { WasmImport } from "../../engine";
import { ADOPT } from "./adopt";
import { Convert } from "./convert";
import { CompileError } from "./errors";
import { Store } from "./store";

/** The bytes of a `BufferSource` as V8's JS API takes one, never a `DataView`. */
export const decodeSource = (value: unknown): ArrayBuffer | ArrayBufferView | undefined =>
  value instanceof ArrayBuffer || (ArrayBuffer.isView(value) && !(value instanceof DataView))
    ? value
    : undefined;

/** `WebAssembly.Module`: compiled code, which instances are made of. */
export class Module {
  readonly #handle: number;

  constructor(bytes: unknown, ...adopted: unknown[]) {
    const [handle] = adopted;
    this.#handle =
      bytes === ADOPT && typeof handle === "number"
        ? handle
        : Module.compile(bytes, "WebAssembly.Module()");
  }

  /** The handle of a module's bytes, or the `CompileError` V8 throws for them under `api`. */
  static compile(bytes: unknown, api: string): number {
    const source = decodeSource(bytes);
    if (source === undefined) throw new TypeError(`${api}: Argument 0 must be a buffer source`);
    const compiled = Store.current.natives.compile(source);
    if (typeof compiled === "string") throw new CompileError(`${api}: ${compiled}`);
    return compiled;
  }

  static validate(source: ArrayBuffer | ArrayBufferView): boolean {
    return Store.current.natives.validate(source);
  }

  /** A module's handle, or `undefined` for any other value. */
  static decode(value: unknown): number | undefined {
    return value instanceof Object && #handle in value ? value.#handle : undefined;
  }

  static imports(module: unknown): Array<{ module: string; name: string; kind: string }> {
    const handle = Module.argument(module, "WebAssembly.Module.imports()");
    return Store.current.natives
      .imports(handle)
      .map(([module, name, kind]: WasmImport) => ({ module, name, kind }));
  }

  static exports(module: unknown): Array<{ name: string; kind: string }> {
    const handle = Module.argument(module, "WebAssembly.Module.exports()");
    return Store.current.natives.exports(handle).map(([name, kind]) => ({ name, kind }));
  }

  static customSections(module: unknown, name: unknown): ArrayBuffer[] {
    const handle = Module.argument(module, "WebAssembly.Module.customSections()");
    if (name === undefined) {
      throw new TypeError("WebAssembly.Module.customSections(): Argument 1 is required");
    }
    return Store.current.natives.sections(handle, Convert.string(name));
  }

  static argument(module: unknown, api: string): number {
    const handle = Module.decode(module);
    if (handle === undefined) {
      throw new TypeError(`${api}: Argument 0 must be a WebAssembly.Module`);
    }
    return handle;
  }
}
