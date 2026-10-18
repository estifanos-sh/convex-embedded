import type { NativeWasm, WasmDispatch, WasmPrimitive, WasmValueType } from "../../engine";
import { Convert } from "./convert";
import { RuntimeError } from "./errors";

/** A JavaScript function a module imports, called with its import's types. */
interface Hosted {
  callable: (...args: unknown[]) => unknown;
  params: WasmValueType[];
  results: WasmValueType[];
}

/** An exported function's handle, its type and its `name`. */
interface Exported {
  handle: number;
  params: WasmValueType[];
  results: WasmValueType[];
}

/**
 * What the JS API keeps of the engine's WebAssembly: the natives, one JavaScript object for each
 * entity handed out (V8 hands the same exported function, memory, table or global back each
 * time), the functions modules import, and the values `externref`s stand for. wasmi frees no
 * entity before the engine ends, so nothing here is released either.
 */
export class Store {
  static #current: Store | undefined;

  readonly convert = new Convert(this);
  /** The objects handed out for each kind's handles. */
  readonly memories = new Map<number, object>();
  readonly tables = new Map<number, object>();
  readonly globals = new Map<number, object>();
  readonly #functions = new Map<number, (...args: unknown[]) => unknown>();
  readonly #exported = new Map<unknown, Exported>();
  readonly #hosted: Hosted[] = [];
  readonly #values: unknown[] = [];
  readonly #indices = new Map<unknown, number>();
  /** The dispatcher the engine calls an imported JavaScript function through. */
  readonly dispatch: WasmDispatch = (host, args) => this.#call(host, args);

  constructor(readonly natives: NativeWasm) {
    Store.#current = this;
  }

  /** The engine's store: the shim installs `WebAssembly` once, before any module runs. */
  static get current(): Store {
    const current = Store.#current;
    if (current === undefined) throw new TypeError("WebAssembly is not installed.");
    return current;
  }

  /** The exported function of a function's handle, made the first time it is handed out. */
  function(handle: number): (...args: unknown[]) => unknown {
    const known = this.#functions.get(handle);
    if (known !== undefined) return known;
    const [params, results] = this.natives.signature(handle);
    const index = this.natives.name(handle);
    const invoke = (...args: unknown[]): unknown => this.invoke(handle, params, results, args);
    // Bound, so its text is native code's and it has no `prototype`, as an exported function.
    const exported = invoke.bind(undefined);
    Object.defineProperty(exported, "length", { value: params.length });
    Object.defineProperty(exported, "name", { value: String(index ?? handle) });
    this.#functions.set(handle, exported);
    this.#exported.set(exported, { handle, params, results });
    return exported;
  }

  /** The handle and type of an exported function, or `undefined` for any other value. */
  exported(value: unknown): Exported | undefined {
    return this.#exported.get(value);
  }

  /** Calls the function of `handle` with `args` converted to its parameters' types. */
  invoke(
    handle: number,
    params: WasmValueType[],
    results: WasmValueType[],
    args: unknown[],
  ): unknown {
    const values: WasmPrimitive[] = [];
    for (const [at, type] of params.entries()) values.push(this.convert.toWasm(args[at], type));
    for (const type of results) {
      if (type === "v128") throw new TypeError("type incompatibility when transforming from/to JS");
    }
    const answered = this.natives.call(handle, values, this.dispatch);
    if (typeof answered === "string") throw new RuntimeError(answered);
    if (results.length === 0) return undefined;
    const out = answered.map((value, at) => this.convert.toJs(value, results[at] ?? "i32"));
    return results.length === 1 ? out[0] : out;
  }

  /** A host function calling `callable` with the types of the import it satisfies. */
  host(
    callable: (...args: unknown[]) => unknown,
    params: WasmValueType[],
    results: WasmValueType[],
  ): number {
    this.#hosted.push({ callable, params, results });
    return this.natives.host(params, results, this.#hosted.length - 1);
  }

  /** The index of the value an `externref` stands for, the same for the same value. */
  lend(value: unknown): number {
    const key = Object.is(value, -0) ? MINUS_ZERO : value;
    const known = this.#indices.get(key);
    if (known !== undefined) return known;
    this.#values.push(value);
    this.#indices.set(key, this.#values.length - 1);
    return this.#values.length - 1;
  }

  /** The value an `externref`'s index stands for. */
  lent(index: number): unknown {
    return this.#values[index];
  }

  #call(host: number, args: WasmPrimitive[]): WasmPrimitive[] {
    const hosted = this.#hosted[host];
    if (hosted === undefined) throw new TypeError("WebAssembly called an import the engine lost.");
    const { callable, params, results } = hosted;
    const values = args.map((value, at) => this.convert.toJs(value, params[at] ?? "i32"));
    const answered = Reflect.apply(callable, undefined, values);
    if (results.length === 0) return [];
    if (results.length === 1) return [this.convert.toWasm(answered, results[0] ?? "i32")];
    return this.convert.many(answered, results);
  }
}

/** `-0` as an `externref`'s key: a `Map` holds `0` and `-0` as one key. */
const MINUS_ZERO = Symbol("-0");
