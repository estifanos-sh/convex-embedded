import type { Instantiated } from "../../../../docs/spec/runtime/browser.yaml";
/** {@link Instantiated} */
declare namespace WebAssembly {
  interface Module {
    readonly __wasmModule: unique symbol;
  }
  interface Memory {
    readonly buffer: ArrayBufferLike;
  }
  interface Instance {
    readonly exports: Record<string, unknown>;
  }
  type Imports = Record<string, Record<string, unknown>>;
  const Module: { prototype: Module; new (bytes: ArrayBuffer): Module };
  const Memory: new (descriptor: { initial: number; maximum: number }) => Memory;
  const Instance: new (module: Module, imports: Imports) => Instance;
  const compileStreaming: ((source: Promise<Response>) => Promise<Module>) | undefined;
  function compile(bytes: ArrayBuffer): Promise<Module>;
  function instantiate(module: Module, imports: Imports): Promise<Instance>;
}
