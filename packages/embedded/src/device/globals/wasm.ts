import type { Globals } from "./globals";
import { Api } from "./wasm/api";
import { CompileError, Errors, LinkError, RuntimeError, SuspendError } from "./wasm/errors";
import { Exception } from "./wasm/exception";
import { Global } from "./wasm/global";
import { Instance } from "./wasm/instance";
import { Memory } from "./wasm/memory";
import { Module } from "./wasm/module";
import { Store } from "./wasm/store";
import { Suspending } from "./wasm/suspending";
import { Table } from "./wasm/table";
import { Tag } from "./wasm/tag";
import { Visible } from "./wasm/visible";

/**
 * `WebAssembly`, the JS API as Convex's V8 defines it (`src/wasm/wasm-js.cc`), over the engine's
 * wasmi (`crates/script/src/native/wasm`): the namespace's properties in V8's order, with V8's
 * attributes. A memory's `buffer` is never transferable, as V8 refuses to transfer one: moving
 * its bytes into another buffer would outlive the memory's next growth.
 */
export class Assembly {
  constructor(readonly globals: Globals) {}

  install(): void {
    const store = new Store(this.globals.engine.natives.wasm);
    const constructor = (name: string): string =>
      `WebAssembly.${name}(): WebAssembly.${name} must be invoked with 'new'`;
    const namespace = {};
    const define = (
      key: string | symbol,
      value: unknown,
      writable: boolean,
      enumerable: boolean,
    ): void => {
      Object.defineProperty(namespace, key, { value, writable, enumerable, configurable: true });
    };
    const visible = <T extends abstract new (...args: never[]) => unknown>(
      name: string,
      target: T,
      statics: string[] = [],
    ): void => {
      define(
        name,
        Visible.of(target, {
          name,
          statics,
          tag: `WebAssembly.${name}`,
          call: constructor(name),
        }),
        true,
        false,
      );
    };
    define("compile", Api.compile, true, true);
    define("validate", Api.validate, true, true);
    define("instantiate", Api.instantiate, true, true);
    visible("Module", Module, ["imports", "exports", "customSections"]);
    visible("Instance", Instance);
    visible("Table", Table);
    visible("Memory", Memory);
    visible("Global", Global);
    visible("Tag", Tag);
    define("JSTag", new Tag({ parameters: ["externref"] }), false, false);
    visible("Exception", Exception);
    define(
      "CompileError",
      Visible.of(CompileError, { name: "CompileError", statics: [] }),
      true,
      false,
    );
    define("LinkError", Visible.of(LinkError, { name: "LinkError", statics: [] }), true, false);
    define(
      "RuntimeError",
      Visible.of(RuntimeError, { name: "RuntimeError", statics: [] }),
      true,
      false,
    );
    visible("Suspending", Suspending);
    define("promising", promising, true, true);
    define(
      "SuspendError",
      Visible.of(SuspendError, { name: "SuspendError", statics: [] }),
      true,
      false,
    );
    define(Symbol.toStringTag, "WebAssembly", false, false);
    new Errors().install();
    Object.defineProperty(globalThis, "WebAssembly", {
      value: namespace,
      writable: true,
      enumerable: false,
      configurable: true,
    });
    this.#guard(store);
  }

  /** `transfer` and its kin refuse a memory's buffer, as V8's do for a non-detachable buffer. */
  #guard(store: Store): void {
    const prototype = ArrayBuffer.prototype;
    for (const name of ["transfer", "transferToFixedLength", "transferToImmutable"]) {
      const original: unknown = Reflect.get(prototype, name);
      if (typeof original !== "function") continue;
      const guarded = {
        [name](this: unknown, ...args: unknown[]): unknown {
          if (store.natives.holds(this)) {
            throw new TypeError(
              `Cannot perform ArrayBuffer.prototype.${name} on a non-detachable ArrayBuffer`,
            );
          }
          return Reflect.apply(original, this, args);
        },
      }[name];
      Object.defineProperty(prototype, name, { value: guarded });
    }
  }
}

/** `WebAssembly.promising`. */
const promising = (exported: unknown): ((...args: unknown[]) => Promise<unknown>) =>
  Suspending.promising(exported);
