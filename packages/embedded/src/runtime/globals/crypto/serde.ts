import { opString, typeName } from "../text/serde";
import type { Keyed } from "../../../../../../docs/spec/runtime/shim.yaml";

/** {@link Keyed} */
export class Serde {
  static fail(message: string): never {
    throw new Error(message);
  }

  static expected(type: string, value: unknown): never {
    return Serde.fail(`serde_v8 error: invalid type; expected: ${type}, got: ${typeName(value)}`);
  }

  /** {@link Keyed} */
  static text(this: void, value: unknown): string {
    return opString(value);
  }

  /** {@link Keyed} */
  static unsigned(value: unknown, bits: 8 | 16 | 32): number {
    const most = 2 ** bits - 1;
    if (typeof value === "number") {
      if (Number.isNaN(value) || value <= 0) return 0;
      return value >= most ? most : Math.trunc(value);
    }
    if (typeof value === "bigint") return Number(BigInt.asUintN(bits, value));
    return Serde.expected("integer", value);
  }

  /** {@link Keyed} */
  static size(this: void, value: unknown): number {
    if (typeof value === "number") {
      if (Number.isNaN(value) || value <= 0) return 0;
      return Math.trunc(value);
    }
    if (typeof value === "bigint") return Number(BigInt.asUintN(64, value));
    return Serde.expected("integer", value);
  }

  /** {@link Keyed} */
  static optional<T>(value: unknown, read: (value: unknown) => T): T | undefined {
    return value === null || value === undefined ? undefined : read(value);
  }

  /** {@link Keyed} */
  static buffer(this: void, value: unknown): Uint8Array {
    return Serde.view(value).slice();
  }

  /** {@link Keyed} */
  static view(this: void, value: unknown): Uint8Array {
    if (ArrayBuffer.isView(value)) {
      if (Serde.resizable(value.buffer)) {
        Serde.fail("serde_v8 error: can't create slice from resizable ArrayBuffer");
      }
      if (!(value.buffer instanceof ArrayBuffer)) return Serde.expected("buffer", value);
      return new Uint8Array(value.buffer, value.byteOffset, value.byteLength);
    }
    if (value instanceof ArrayBuffer) {
      if (Serde.resizable(value))
        Serde.fail("serde_v8 error: can't create slice from resizable ArrayBuffer");
      return new Uint8Array(value);
    }
    return Serde.expected("buffer", value);
  }

  private static resizable(buffer: ArrayBufferLike): boolean {
    return "resizable" in buffer && buffer.resizable === true;
  }

  /** {@link Keyed} */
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

  /** {@link Keyed} */
  private static expecting(variants: readonly string[]): string {
    const quoted = variants.map((variant) => `\`${variant}\``);
    if (quoted.length === 0) return "there are no variants";
    if (quoted.length === 1) return `expected ${quoted[0]}`;
    if (quoted.length === 2) return `expected ${quoted[0]} or ${quoted[1]}`;
    return `expected one of ${quoted.join(", ")}`;
  }

  /** {@link Keyed} */
  static sequence<T>(value: unknown, read: (value: unknown) => T): T[] {
    if (!Array.isArray(value)) return Serde.expected("array", value);
    const out: T[] = [];
    for (let at = 0; at < value.length; at += 1) out.push(read(value[at]));
    return out;
  }

  /** {@link Keyed} */
  static struct(value: unknown): Struct {
    if ((typeof value !== "object" && typeof value !== "function") || value === null) {
      return Serde.expected("object", value);
    }
    return new Struct(value);
  }

  /** {@link Keyed} */
  static missing(name: string): never {
    return Serde.fail(`missing field \`${name}\``);
  }

  /** {@link Keyed} */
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

  /** {@link Keyed} */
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

/** {@link Keyed} */
export class Struct {
  constructor(readonly value: object) {}

  /** {@link Keyed} */
  read<T>(name: string, read: (value: unknown) => T): T | undefined {
    const value: unknown = Reflect.get(this.value, name);
    return value === undefined ? undefined : read(value);
  }
}
