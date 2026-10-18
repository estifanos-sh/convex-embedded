import type { WasmPrimitive, WasmValueType } from "../../engine";
import { ADOPT } from "./adopt";
import { Convert } from "./convert";
import { Descriptor } from "./descriptor";
import { Store } from "./store";

/** V8's limit on a table's initial length (`kV8MaxWasmTableInitEntries`). */
const MAX_INITIAL = 10_000_000;
/** The largest maximum a 32-bit table declares. */
const MAX_LENGTH = 0xffff_ffff;

/** A table's element type, or `undefined` for a name that is none. */
const decodeElement = (name: string): "anyfunc" | "externref" | undefined =>
  name === "anyfunc" || name === "funcref"
    ? "anyfunc"
    : name === "externref"
      ? "externref"
      : undefined;

/** `WebAssembly.Table`: references to functions or to JavaScript values. */
export class Table {
  readonly #handle: number;
  readonly #type: WasmValueType;

  constructor(descriptor: unknown, ...rest: unknown[]) {
    const store = Store.current;
    const [given] = rest;
    if (descriptor === ADOPT && typeof given === "number") {
      this.#handle = given;
    } else {
      const api = "WebAssembly.Table()";
      if (!Convert.object(descriptor)) {
        throw new TypeError(`${api}: Argument 0 must be a table descriptor`);
      }
      const element = decodeElement(String(Reflect.get(descriptor, "element")));
      if (element === undefined) {
        throw new TypeError(
          `${api}: Descriptor property 'element' must be a WebAssembly reference type`,
        );
      }
      const read = new Descriptor(descriptor, api);
      read.address();
      const initial = read.initial(MAX_INITIAL);
      const maximum = read.maximum(initial, MAX_LENGTH);
      const type = element === "anyfunc" ? "funcref" : "externref";
      const value =
        type === "funcref" && rest.length > 0
          ? store.convert.function(given, `${api}: Argument 1 is invalid for table: `)
          : store.convert.given(rest, type);
      this.#handle = store.natives.table(element, initial, maximum ?? -1, value);
    }
    this.#type = store.natives.element(this.#handle) === "anyfunc" ? "funcref" : "externref";
    store.tables.set(this.#handle, this);
  }

  /** The table of a handle, the same object each time. */
  static of(handle: number): Table {
    const known = Store.current.tables.get(handle);
    return known instanceof Table ? known : new Table(ADOPT, handle);
  }

  /** A table's handle, or `undefined` for any other value. */
  static decode(value: unknown): number | undefined {
    return value instanceof Object && #handle in value ? value.#handle : undefined;
  }

  get length(): number {
    const handle = Table.receiver(this, "WebAssembly.Table.length()");
    return Store.current.natives.length(handle);
  }

  grow(delta: unknown, ...value: unknown[]): number {
    const api = "WebAssembly.Table.grow()";
    const handle = Table.receiver(this, api);
    const store = Store.current;
    const count = Descriptor.unsigned(delta, `${api}: Argument 0`);
    const init = this.#element(value, `${api}: Argument 1 is invalid for table: `);
    const old = store.natives.extend(handle, count, init);
    if (old < 0) throw new RangeError(`${api}: failed to grow table by ${count}`);
    return old;
  }

  set(index: unknown, ...value: unknown[]): void {
    const api = "WebAssembly.Table.set()";
    const handle = Table.receiver(this, api);
    const store = Store.current;
    const at = this.#index(handle, index, api);
    const element = this.#element(value, `${api}: Argument 1 is invalid for table: `);
    store.natives.set(handle, at, element);
  }

  get(index: unknown): unknown {
    const api = "WebAssembly.Table.get()";
    const handle = Table.receiver(this, api);
    const store = Store.current;
    const at = this.#index(handle, index, api);
    return store.convert.toJs(store.natives.get(handle, at), this.#type);
  }

  /** An optional element argument as the table's element type, with V8's texts under `api`. */
  #element(value: unknown[], api: string): WasmPrimitive {
    const convert = Store.current.convert;
    return this.#type === "funcref" && value.length > 0
      ? convert.function(value[0], api)
      : convert.given(value, this.#type);
  }

  #index(handle: number, index: unknown, api: string): number {
    const at = Descriptor.unsigned(index, `${api}: Argument 0`);
    const length = Store.current.natives.length(handle);
    if (at >= length) {
      const type = this.#type === "funcref" ? "funcref" : "externref";
      throw new RangeError(`${api}: invalid address ${at} in ${type} table of size ${length}`);
    }
    return at;
  }

  static receiver(value: unknown, api: string): number {
    const handle = Table.decode(value);
    if (handle === undefined) throw new TypeError(`${api}: Receiver is not a WebAssembly.Table`);
    return handle;
  }
}
