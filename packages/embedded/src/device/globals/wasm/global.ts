import type { WasmValueType } from "../../engine";
import { ADOPT } from "./adopt";
import { Convert, INCOMPATIBLE } from "./convert";
import { Store } from "./store";

/** A global's value type, or `undefined` for a name that is none. */
export const decodeValueType = (name: string): WasmValueType | undefined => {
  switch (name) {
    case "i32":
    case "i64":
    case "f32":
    case "f64":
    case "v128":
    case "externref":
    case "funcref":
      return name;
    case "anyfunc":
      return "funcref";
    default:
      return undefined;
  }
};

/** `WebAssembly.Global`: one value, mutable or not. */
export class Global {
  readonly #handle: number;
  readonly #type: WasmValueType;
  readonly #mutable: boolean;

  constructor(descriptor: unknown, ...rest: unknown[]) {
    const store = Store.current;
    const [given] = rest;
    if (descriptor === ADOPT && typeof given === "number") {
      this.#handle = given;
      [this.#type, this.#mutable] = store.natives.kind(given);
    } else {
      const api = "WebAssembly.Global()";
      if (!Convert.object(descriptor)) {
        throw new TypeError(`${api}: Argument 0 must be a global descriptor`);
      }
      const mutable = Boolean(Reflect.get(descriptor, "mutable"));
      const type = decodeValueType(String(Reflect.get(descriptor, "value")));
      if (type === undefined) {
        throw new TypeError(`${api}: Descriptor property 'value' must be a WebAssembly type`);
      }
      if (type === "v128") {
        throw new TypeError(`${api}: A global of type 'v128' cannot be created in JavaScript`);
      }
      const value =
        given === undefined
          ? store.convert.given([], type)
          : type === "funcref"
            ? store.convert.function(given, `${api}: `)
            : store.convert.toWasm(given, type);
      this.#handle = store.natives.global(type, mutable, value);
      this.#type = type;
      this.#mutable = mutable;
    }
    store.globals.set(this.#handle, this);
  }

  /** The global of a handle, the same object each time. */
  static of(handle: number): Global {
    const known = Store.current.globals.get(handle);
    return known instanceof Global ? known : new Global(ADOPT, handle);
  }

  /** A global's handle, or `undefined` for any other value. */
  static decode(value: unknown): number | undefined {
    return value instanceof Object && #handle in value ? value.#handle : undefined;
  }

  valueOf(): unknown {
    Global.receiver(this, "WebAssembly.Global.valueOf()");
    return this.#read("WebAssembly.Global.valueOf()");
  }

  get value(): unknown {
    Global.receiver(this, "get WebAssembly.Global.value)");
    return this.#read("get WebAssembly.Global.value)");
  }

  set value(value: unknown) {
    const api = "set WebAssembly.Global.value)";
    const handle = Global.receiver(this, api);
    if (!this.#mutable) throw new TypeError(`${api}: Can't set the value of an immutable global.`);
    if (this.#type === "v128") throw new TypeError(`${api}: ${INCOMPATIBLE}`);
    const store = Store.current;
    const converted =
      this.#type === "funcref"
        ? store.convert.function(value, `${api}: `)
        : store.convert.toWasm(value, this.#type);
    store.natives.write(handle, converted);
  }

  #read(api: string): unknown {
    const handle = Global.receiver(this, api);
    if (this.#type === "v128") throw new TypeError(`${api}: ${INCOMPATIBLE}`);
    const store = Store.current;
    return store.convert.toJs(store.natives.read(handle), this.#type);
  }

  static receiver(value: unknown, api: string): number {
    const handle = Global.decode(value);
    if (handle === undefined) throw new TypeError(`${api}: Receiver is not a WebAssembly.Global`);
    return handle;
  }
}
