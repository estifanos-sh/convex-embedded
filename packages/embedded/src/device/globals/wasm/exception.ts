import type { WasmPrimitive, WasmValueType } from "../../engine";
import { Convert } from "./convert";
import { Descriptor } from "./descriptor";
import { Store } from "./store";
import { Tag } from "./tag";

/** `WebAssembly.Exception`: a tag and its payload, converted to the tag's types. */
export class Exception {
  readonly #tag: object;
  readonly #types: WasmValueType[];
  readonly #payload: WasmPrimitive[];

  constructor(tag: unknown, payload: unknown, ...options: unknown[]) {
    const api = "WebAssembly.Exception()";
    const types = Tag.decode(tag);
    if (types === undefined || !Convert.object(tag)) {
      throw new TypeError(`${api}: Argument 0 must be a WebAssembly tag`);
    }
    if (!Convert.object(payload) || typeof Reflect.get(payload, Symbol.iterator) !== "function") {
      throw new TypeError(`${api}: Argument 1 must be an iterable object`);
    }
    const values = Array.from(Exception.#iterate(payload));
    if (values.length !== types.length) {
      throw new TypeError(`${api}: Number of exception values does not match signature length`);
    }
    const store = Store.current;
    this.#tag = tag;
    this.#types = types;
    this.#payload = values.map((value, at) => store.convert.toWasm(value, types[at] ?? "i32"));
    const [given] = options;
    if (Convert.object(given) && Reflect.get(given, "traceStack")) {
      Object.defineProperty(this, "stack", {
        value: new Error().stack,
        writable: true,
        enumerable: false,
        configurable: true,
      });
    }
  }

  getArg(tag: unknown, index: unknown): unknown {
    const api = "WebAssembly.Exception.getArg()";
    this.#check(api);
    if (Tag.decode(tag) === undefined) {
      throw new TypeError(`${api}: Argument 0 must be a WebAssembly.Tag`);
    }
    if (tag !== this.#tag) {
      throw new TypeError(`${api}: First argument does not match the exception tag`);
    }
    const at = Descriptor.unsigned(index, `${api}: Argument 1`);
    const value = this.#payload[at];
    const type = this.#types[at];
    if (value === undefined || type === undefined) {
      throw new RangeError(`${api}: Index out of range`);
    }
    return Store.current.convert.toJs(value, type);
  }

  is(tag: unknown): boolean {
    const api = "WebAssembly.Exception.is()";
    this.#check(api);
    if (Tag.decode(tag) === undefined) {
      throw new TypeError(`${api}: Argument 0 must be a WebAssembly.Tag`);
    }
    return tag === this.#tag;
  }

  /** What a trace of the stack holds: none, unless `traceStack` gave the exception its own. */
  get stack(): unknown {
    return undefined;
  }

  #check(api: string): void {
    if (!(this instanceof Object && #tag in this)) {
      throw new TypeError(`${api}: Receiver is not a WebAssembly.Exception`);
    }
  }

  static *#iterate(value: object): Generator<unknown> {
    const iterator: unknown = Reflect.apply(Reflect.get(value, Symbol.iterator), value, []);
    if (!Convert.object(iterator))
      throw new TypeError("Result of the Symbol.iterator method is not an object");
    for (;;) {
      const step: unknown = Reflect.apply(Reflect.get(iterator, "next"), iterator, []);
      if (!Convert.object(step))
        throw new TypeError(`Iterator result ${String(step)} is not an object`);
      if (Reflect.get(step, "done")) return;
      yield Reflect.get(step, "value");
    }
  }
}
