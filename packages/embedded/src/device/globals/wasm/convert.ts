import type { WasmPrimitive, WasmValueType } from "../../engine";
import type { Store } from "./store";

/** V8's text for a value no JavaScript value converts to or from. */
export const INCOMPATIBLE = "type incompatibility when transforming from/to JS";

/**
 * The JS API's conversions between JavaScript and WebAssembly values (`ToWebAssemblyValue`,
 * `ToJSValue`), with V8's error texts: a value bound for WebAssembly becomes the primitive the
 * engine reads for its type.
 */
export class Convert {
  constructor(private readonly store: Store) {}

  /** `ToWebAssemblyValue(value, type)`. */
  toWasm(value: unknown, type: WasmValueType): WasmPrimitive {
    switch (type) {
      case "i32":
        return Convert.number(value) | 0;
      case "i64":
        return Convert.bigint(value);
      case "f32":
        return Math.fround(Convert.number(value));
      case "f64":
        return Convert.number(value);
      case "funcref": {
        if (value === null) return null;
        const exported = this.store.exported(value);
        if (exported === undefined) throw new TypeError(INCOMPATIBLE);
        return exported.handle;
      }
      case "externref":
        return value === null ? null : this.store.lend(value);
      case "v128":
        throw new TypeError(INCOMPATIBLE);
    }
  }

  /** A function reference stored from JavaScript: `null` or an exported function, else V8's text. */
  function(value: unknown, api: string): WasmPrimitive {
    if (value !== null && this.store.exported(value) === undefined) {
      throw new TypeError(
        `${api}function-typed object must be null (if nullable) or a Wasm function object`,
      );
    }
    return this.toWasm(value, "funcref");
  }

  /**
   * The first of an optional argument's `rest` as a value of `type`, or the type's default when
   * it is missing (`DefaultValue`): zero, `null` for a `funcref`, `undefined` for an `externref`.
   */
  given(rest: unknown[], type: WasmValueType): WasmPrimitive {
    if (rest.length > 0) return this.toWasm(rest[0], type);
    switch (type) {
      case "i64":
        return 0n;
      case "funcref":
        return null;
      case "externref":
        return this.store.lend(undefined);
      default:
        return 0;
    }
  }

  /** `ToJSValue(value)` for a value of `type`. */
  toJs(value: WasmPrimitive, type: WasmValueType): unknown {
    if (value === null) return null;
    if (type === "funcref" && typeof value === "number") return this.store.function(value);
    if (type === "externref" && typeof value === "number") return this.store.lent(value);
    return value;
  }

  /** A host function's results of `types` from the iterable it returned. */
  many(value: unknown, types: WasmValueType[]): WasmPrimitive[] {
    if (!Convert.object(value)) throw new TypeError("multi-return value must be iterable");
    const items = Array.from(iterable(value));
    if (items.length !== types.length) throw new TypeError("multi-return length mismatch");
    return items.map((item, at) => this.toWasm(item, types[at] ?? "i32"));
  }

  /** `ToNumber`, with V8's texts for what does not convert. */
  static number(value: unknown): number {
    const primitive = Convert.primitive(value);
    if (typeof primitive === "bigint") {
      throw new TypeError("Cannot convert a BigInt value to a number");
    }
    if (typeof primitive === "symbol") {
      throw new TypeError("Cannot convert a Symbol value to a number");
    }
    return Number(primitive);
  }

  /** `ToBigInt64`: `ToBigInt`, wrapped to 64 bits, with V8's texts. */
  static bigint(value: unknown): bigint {
    const primitive = Convert.primitive(value);
    switch (typeof primitive) {
      case "bigint":
        return BigInt.asIntN(64, primitive);
      case "boolean":
        return primitive ? 1n : 0n;
      case "string":
        try {
          return BigInt.asIntN(64, BigInt(primitive));
        } catch {
          throw new SyntaxError(`Cannot convert ${primitive} to a BigInt`);
        }
      case "symbol":
        throw new TypeError(`Cannot convert ${String(primitive)} to a BigInt`);
      default:
        throw new TypeError(`Cannot convert ${String(primitive)} to a BigInt`);
    }
  }

  /** `ToString`. */
  static string(value: unknown): string {
    const primitive = Convert.primitive(value, "string");
    if (typeof primitive === "symbol") {
      throw new TypeError("Cannot convert a Symbol value to a string");
    }
    if (typeof primitive === "string") return primitive;
    if (Convert.object(primitive)) return "";
    return String(primitive);
  }

  static object(value: unknown): value is object {
    return (typeof value === "object" && value !== null) || typeof value === "function";
  }

  /** `ToPrimitive(value, hint)`. */
  static primitive(value: unknown, hint: "number" | "string" = "number"): unknown {
    if (!Convert.object(value)) return value;
    const exotic: unknown = Reflect.get(value, Symbol.toPrimitive);
    if (exotic !== undefined && exotic !== null) {
      if (typeof exotic !== "function") {
        throw new TypeError("Cannot convert object to primitive value");
      }
      const result: unknown = Reflect.apply(exotic, value, [hint]);
      if (Convert.object(result)) throw new TypeError("Cannot convert object to primitive value");
      return result;
    }
    for (const name of hint === "number" ? ["valueOf", "toString"] : ["toString", "valueOf"]) {
      const method: unknown = Reflect.get(value, name);
      if (typeof method !== "function") continue;
      const result: unknown = Reflect.apply(method, value, []);
      if (!Convert.object(result)) return result;
    }
    throw new TypeError("Cannot convert object to primitive value");
  }
}

function* iterable(value: object): Generator<unknown> {
  const iterator: unknown = Reflect.get(value, Symbol.iterator);
  if (typeof iterator !== "function") throw new TypeError("multi-return value must be iterable");
  const items: unknown = Reflect.apply(iterator, value, []);
  if (!Convert.object(items))
    throw new TypeError("Result of the Symbol.iterator method is not an object");
  const next: unknown = Reflect.get(items, "next");
  for (;;) {
    if (typeof next !== "function") throw new TypeError(`${String(next)} is not a function`);
    const step: unknown = Reflect.apply(next, items, []);
    if (!Convert.object(step))
      throw new TypeError(`Iterator result ${String(step)} is not an object`);
    if (Reflect.get(step, "done")) return;
    yield Reflect.get(step, "value");
  }
}
