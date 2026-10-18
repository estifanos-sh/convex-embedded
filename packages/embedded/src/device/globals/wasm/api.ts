import { ADOPT } from "./adopt";
import { Convert } from "./convert";
import { Instance } from "./instance";
import { decodeSource, Module } from "./module";

/**
 * `WebAssembly.validate`, `compile` and `instantiate`. Convex's V8 compiles synchronously
 * (`--no-wasm-async-compilation`, `crates/isolate/src/client.rs`): the promises `compile` and
 * `instantiate` answer are settled before they return, as these settle them.
 */
export class Api {
  static validate(this: void, bytes: unknown): boolean {
    const source = decodeSource(bytes);
    if (source === undefined) {
      throw new TypeError("WebAssembly.validate(): Argument 0 must be a buffer source");
    }
    return Module.validate(source);
  }

  static compile(this: void, bytes: unknown): Promise<Module> {
    return new Promise((resolve) => {
      resolve(new Module(ADOPT, Module.compile(bytes, "WebAssembly.compile()")));
    });
  }

  /**
   * A module's overload instantiates before it returns; the bytes' overload compiles before it
   * returns and instantiates in the job that follows, as V8 does.
   */
  static instantiate(this: void, source: unknown, ...rest: unknown[]): Promise<unknown> {
    const [imports] = rest;
    const api = "WebAssembly.instantiate()";
    const handle = Module.decode(source);
    if (handle !== undefined) {
      return new Promise((resolve) => {
        resolve(new Instance(ADOPT, Instance.instantiate(handle, imports, api)));
      });
    }
    const compiled = new Promise<Module>((resolve) => {
      if (decodeSource(source) === undefined) {
        throw new TypeError(
          `${api}: Argument 0 must be a buffer source or a WebAssembly.Module object`,
        );
      }
      if (imports !== undefined && !Convert.object(imports)) {
        throw new TypeError(`${api}: Argument 1 must be an object`);
      }
      resolve(new Module(ADOPT, Module.compile(source, api)));
    });
    return compiled.then((module) => {
      const instance = Instance.instantiate(Module.argument(module, api), imports, api);
      return { module, instance: new Instance(ADOPT, instance) };
    });
  }
}
