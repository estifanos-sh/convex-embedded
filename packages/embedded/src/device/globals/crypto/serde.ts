/**
 * How Convex's Web Crypto ops read their arguments: through serde_v8 (`serde_v8/de.rs` 0.311), with
 * its words for a value of the wrong type (`serde_v8/error.rs`), V8's `Value::type_repr` names,
 * serde's own `unknown variant` and `missing field` texts, and its loose conversions (a boolean is
 * `true` alone, an integer saturates, a field set to `undefined` is absent). Every failure is the
 * plain `Error` Convex's `InvalidArgument` metadata surfaces as.
 */
export class Serde {
  static fail(message: string): never {
    throw new Error(message);
  }

  /** The name V8's `Value::type_repr` gives `value`. */
  static kind(this: void, value: unknown): string {
    if (value === null) return "null";
    switch (typeof value) {
      case "undefined":
        return "undefined";
      case "number":
        return "Number";
      case "boolean":
        return "Boolean";
      case "bigint":
        return "bigint";
      case "symbol":
        return "symbol";
      case "string":
        return "string";
      case "function":
        return Serde.callable(value);
      default:
        return Serde.thing(value);
    }
  }

  private static callable(value: object): string {
    const prototype = Object.getPrototypeOf(value);
    if (
      prototype === Object.getPrototypeOf(function* generator() {}) ||
      prototype === Object.getPrototypeOf(async function* generator() {})
    ) {
      return "Generator function";
    }
    if (prototype === Object.getPrototypeOf(async () => {})) return "Async function";
    return "function";
  }

  private static thing(value: object): string {
    if (typeof SharedArrayBuffer === "function" && value instanceof SharedArrayBuffer) {
      return "SharedArrayBuffer";
    }
    if (value instanceof DataView) return "DataView";
    for (const type of [
      BigUint64Array,
      BigInt64Array,
      Float64Array,
      Float32Array,
      Int32Array,
      Uint32Array,
      Int16Array,
      Uint16Array,
      Int8Array,
      Uint8ClampedArray,
      Uint8Array,
    ]) {
      if (value instanceof type) return type.name;
    }
    if (ArrayBuffer.isView(value)) return "TypedArray";
    if (value instanceof ArrayBuffer) return "ArrayBuffer";
    if (value instanceof WeakSet) return "WeakSet";
    if (value instanceof WeakMap) return "WeakMap";
    const tag = Object.prototype.toString.call(value);
    if (tag === "[object Set Iterator]") return "Set Iterator";
    if (tag === "[object Map Iterator]") return "Map Iterator";
    if (value instanceof Set) return "Set";
    if (value instanceof Map) return "Map";
    if (value instanceof Promise) return "Promise";
    if (value instanceof RegExp) return "RegExp";
    if (value instanceof Date) return "Date";
    if (Array.isArray(value)) return "array";
    return "unknown";
  }

  static expected(type: string, value: unknown): never {
    return Serde.fail(`serde_v8 error: invalid type; expected: ${type}, got: ${Serde.kind(value)}`);
  }

  /** A string, or a `String` object's text. */
  static text(this: void, value: unknown): string {
    if (typeof value === "string") return value;
    if (value instanceof String) return value.toString();
    return Serde.expected("string", value);
  }

  /** An unsigned integer of `bits`: a number saturates, a bigint wraps, as Rust's `as` casts. */
  static unsigned(value: unknown, bits: 8 | 16 | 32): number {
    const most = 2 ** bits - 1;
    if (typeof value === "number") {
      if (Number.isNaN(value) || value <= 0) return 0;
      return value >= most ? most : Math.trunc(value);
    }
    if (typeof value === "bigint") return Number(BigInt.asUintN(bits, value));
    return Serde.expected("integer", value);
  }

  /** A `usize`, which a number saturates to and a bigint wraps to. */
  static size(this: void, value: unknown): number {
    if (typeof value === "number") {
      if (Number.isNaN(value) || value <= 0) return 0;
      return Math.trunc(value);
    }
    if (typeof value === "bigint") return Number(BigInt.asUintN(64, value));
    return Serde.expected("integer", value);
  }

  /** `value`, or `undefined` for serde's `None` (`null` or `undefined`). */
  static optional<T>(value: unknown, read: (value: unknown) => T): T | undefined {
    return value === null || value === undefined ? undefined : read(value);
  }

  /** A copy of the bytes an `ArrayBuffer` or a view over one holds. */
  static buffer(this: void, value: unknown): Uint8Array {
    if (ArrayBuffer.isView(value)) {
      if (Serde.resizable(value.buffer)) {
        Serde.fail("serde_v8 error: can't create slice from resizable ArrayBuffer");
      }
      if (!(value.buffer instanceof ArrayBuffer)) return Serde.expected("buffer", value);
      return new Uint8Array(value.buffer, value.byteOffset, value.byteLength).slice();
    }
    if (value instanceof ArrayBuffer) {
      if (Serde.resizable(value))
        Serde.fail("serde_v8 error: can't create slice from resizable ArrayBuffer");
      return new Uint8Array(value).slice();
    }
    return Serde.expected("buffer", value);
  }

  private static resizable(buffer: ArrayBufferLike): boolean {
    return "resizable" in buffer && buffer.resizable === true;
  }

  /**
   * A unit variant of an enum: a string naming it, or an object of one own key naming it, as
   * serde_v8's `deserialize_enum` reads one.
   */
  static variant<T extends string>(value: unknown, variants: readonly T[]): T {
    let tag: unknown;
    if (typeof value === "string" || value instanceof String) {
      tag = value;
    } else if (typeof value === "object" && value !== null) {
      const names = Object.keys(value);
      if (names.length !== 1) {
        Serde.fail(`serde_v8 error: length mismatch, got: ${names.length}, expected: 1`);
      }
      const name = names[0] ?? "";
      tag = /^(0|[1-9][0-9]*)$/.test(name) && Number(name) < 2 ** 32 - 1 ? Number(name) : name;
    } else {
      return Serde.expected("enum", value);
    }
    const text = Serde.text(tag);
    const found = variants.find((variant) => variant === text);
    if (found === undefined)
      Serde.fail(`unknown variant \`${text}\`, ${Serde.expecting(variants)}`);
    return found;
  }

  /** serde's `OneOf`: what an `unknown variant` error says was expected. */
  private static expecting(variants: readonly string[]): string {
    const quoted = variants.map((variant) => `\`${variant}\``);
    if (quoted.length === 0) return "there are no variants";
    if (quoted.length === 1) return `expected ${quoted[0]}`;
    if (quoted.length === 2) return `expected ${quoted[0]} or ${quoted[1]}`;
    return `expected one of ${quoted.join(", ")}`;
  }

  /** A sequence: a JavaScript array, read element by element. */
  static sequence<T>(value: unknown, read: (value: unknown) => T): T[] {
    if (!Array.isArray(value)) return Serde.expected("array", value);
    const out: T[] = [];
    for (let at = 0; at < value.length; at += 1) out.push(read(value[at]));
    return out;
  }

  /** A struct's fields as serde_v8 reads them: by name through the prototype chain. */
  static struct(value: unknown): Struct {
    if ((typeof value !== "object" && typeof value !== "function") || value === null) {
      return Serde.expected("object", value);
    }
    return new Struct(value);
  }

  /** serde's error for a struct field `name` that is absent. */
  static missing(name: string): never {
    return Serde.fail(`missing field \`${name}\``);
  }

  /**
   * An algorithm identifier that is a name alone, a string or an object with a `name` key, read
   * as Convex's `nullary_algorithm` visitor reads one (its name uppercased), then matched against
   * `variants`.
   */
  static nullary<T extends string>(value: unknown, variants: readonly T[]): T {
    const name = Serde.nullaryName(value).replace(/[a-z]/g, (letter) => letter.toUpperCase());
    return Serde.variant(name, variants);
  }

  private static nullaryName(value: unknown): string {
    const expecting = "expected a string or object with a `name` key";
    if (value === null || value === undefined) Serde.fail(`invalid type: unit value, ${expecting}`);
    if (typeof value === "boolean") Serde.fail(`invalid type: boolean \`${value}\`, ${expecting}`);
    if (typeof value === "number") Serde.fail(`invalid type: ${Serde.number(value)}, ${expecting}`);
    if (typeof value === "bigint") Serde.fail("serde_v8 error: unsupported type");
    if (typeof value === "string") return value;
    if (Array.isArray(value)) Serde.fail(`invalid type: sequence, ${expecting}`);
    if (ArrayBuffer.isView(value) || value instanceof ArrayBuffer) {
      Serde.fail(`invalid type: byte array, ${expecting}`);
    }
    if (typeof value !== "object") return Serde.expected("object", value);
    const entries =
      value instanceof Map
        ? Array.from(
            value.entries(),
            ([key, inner]: [unknown, unknown]) => [Serde.text(key), inner] as const,
          )
        : Object.keys(value).map((key) => [key, Reflect.get(value, key)] as const);
    let name: string | undefined;
    for (const [key, inner] of entries) {
      if (inner === undefined && !(value instanceof Map)) continue;
      if (key === "name") name = Serde.text(inner);
    }
    return name ?? Serde.missing("name");
  }

  /** serde's `Unexpected` text for a number serde_v8 hands its visitor. */
  private static number(value: number): string {
    if (Number.isInteger(value) && value >= 0 && value <= 2 ** 32 - 1 && !Object.is(value, -0)) {
      return `integer \`${value}\``;
    }
    if (Number.isInteger(value) && value < 0 && value >= -(2 ** 31)) return `integer \`${value}\``;
    const text = String(value);
    const decimal = /[.eE]|inf|NaN/.test(text) ? text : `${text}.0`;
    return `floating point \`${decimal}\``;
  }
}

/** An object serde_v8 reads a struct from: each field its own property or an inherited one. */
export class Struct {
  constructor(readonly value: object) {}

  /** Field `name` read by `read`, or `undefined` when it is absent or `undefined`. */
  read<T>(name: string, read: (value: unknown) => T): T | undefined {
    const value: unknown = Reflect.get(this.value, name);
    return value === undefined ? undefined : read(value);
  }
}
