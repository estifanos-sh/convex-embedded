import { ADOPT } from "./adopt";
import { Convert } from "./convert";
import { LinkError, RuntimeError } from "./errors";
import { Global } from "./global";
import { Memory } from "./memory";
import { Module } from "./module";
import { Store } from "./store";
import { Suspending } from "./suspending";
import { Table } from "./table";

/** `WebAssembly.Instance`: a module's instance, its `exports` frozen. */
export class Instance {
  readonly #exports: object;

  constructor(module: unknown, ...rest: unknown[]) {
    const [imports] = rest;
    const api = "WebAssembly.Instance()";
    const handle =
      module === ADOPT && typeof imports === "number"
        ? imports
        : Instance.instantiate(Module.argument(module, api), imports, api);
    this.#exports = Instance.exports(handle);
  }

  get exports(): object {
    if (!(this instanceof Object && #exports in this)) {
      throw new TypeError("WebAssembly.Instance.exports(): Receiver is not a WebAssembly.Instance");
    }
    return this.#exports;
  }

  /**
   * Instantiates the module of `handle` with `imports` as the JS API reads them (`read the
   * imports`): every import is read and checked before the instance is made, with V8's texts
   * under `api`.
   */
  static instantiate(handle: number, imports: unknown, api: string): number {
    const store = Store.current;
    const declared = store.natives.imports(handle);
    if (imports !== undefined && !Convert.object(imports)) {
      throw new TypeError(`${api}: Argument 1 must be an object`);
    }
    if (declared.length > 0 && imports === undefined) {
      throw new TypeError(`${api}: Imports argument must be present and must be an object`);
    }
    const values = declared.map(([name, field], at) => {
      const namespace: unknown = imports === undefined ? undefined : Reflect.get(imports, name);
      if (!Convert.object(namespace)) {
        throw new TypeError(`${api}: Import #${at} "${name}": module is not an object or function`);
      }
      const value: unknown = Reflect.get(namespace, field);
      return value;
    });
    const refuse = (at: number, reason: string): LinkError => {
      const [name, field] = declared[at] ?? ["", ""];
      return new LinkError(`${api}: Import #${at} "${name}" "${field}": ${reason}`);
    };
    // V8 checks every memory before any other import (`InstanceBuilder::ProcessImportedMemories`).
    const handles = declared.map(([, , kind], at) => {
      if (kind !== "memory") return -1;
      const memory = Memory.decode(values[at]);
      if (memory === undefined)
        throw refuse(at, "memory import must be a WebAssembly.Memory object");
      return memory;
    });
    for (const [at, [, , kind, type]] of declared.entries()) {
      const value = values[at];
      switch (kind) {
        case "function": {
          const [params, results] = type;
          const suspending = Suspending.decode(value);
          if (suspending !== undefined) {
            handles[at] = store.host(suspending, params, results);
            break;
          }
          if (typeof value !== "function") throw refuse(at, "function import requires a callable");
          const exported = store.exported(value);
          handles[at] =
            exported?.handle ??
            store.host((...args) => Reflect.apply(value, undefined, args), params, results);
          break;
        }
        case "memory":
          break;
        case "table": {
          const table = Table.decode(value);
          if (table === undefined) throw refuse(at, "table import requires a WebAssembly.Table");
          handles[at] = table;
          break;
        }
        case "global": {
          const global = Global.decode(value);
          if (global !== undefined) {
            handles[at] = global;
            break;
          }
          const [valueType, mutable] = type;
          if (mutable) {
            throw refuse(at, "imported mutable global must be a WebAssembly.Global object");
          }
          if (
            ((valueType === "i32" || valueType === "f32" || valueType === "f64") &&
              typeof value !== "number") ||
            (valueType === "i64" && typeof value !== "bigint")
          ) {
            throw refuse(
              at,
              "global import must be a number, valid Wasm reference, or WebAssembly.Global object",
            );
          }
          if (valueType === "funcref" && value !== null && store.exported(value) === undefined) {
            throw refuse(at, "imported funcref global must be null or a WebAssembly function");
          }
          handles[at] = store.natives.global(
            valueType,
            false,
            store.convert.toWasm(value, valueType),
          );
          break;
        }
        case "tag":
          throw refuse(at, "tag import requires a WebAssembly.Tag");
      }
    }
    const made = store.natives.instantiate(handle, handles, store.dispatch);
    if (typeof made === "number") return made;
    if (made[0] === "link") throw refuse(made[2], made[1]);
    if (made[0] === "segment") throw new RuntimeError(`${api}: ${made[1]}`);
    throw new RuntimeError(made[1]);
  }

  /** An instance's exports object: frozen, without a prototype, in the module's order. */
  static exports(instance: number): object {
    const store = Store.current;
    const out: Record<string, unknown> = {};
    Object.setPrototypeOf(out, null);
    for (const [name, kind, handle] of store.natives.exported(instance)) {
      out[name] =
        kind === "function"
          ? store.function(handle)
          : kind === "memory"
            ? Memory.of(handle)
            : kind === "table"
              ? Table.of(handle)
              : kind === "global"
                ? Global.of(handle)
                : undefined;
    }
    return Object.freeze(out);
  }
}
