import type { Located } from "../../../../../../docs/spec/runtime/shim.yaml";
/** {@link Located} */
export class Options {
  constructor(
    readonly object: object,
    readonly method: string,
  ) {}

  /** {@link Located} */
  static coerce(value: unknown, method: string): Options {
    if (value === undefined) return new Options(Object.create(null), method);
    if (value === null) throw new TypeError(`${method} called on null or undefined`);
    return new Options(Object(value), method);
  }

  /** {@link Located} */
  static object(value: unknown, method: string): Options {
    if (value === undefined) return new Options(Object.create(null), method);
    if ((typeof value === "object" && value !== null) || typeof value === "function") {
      return new Options(value, method);
    }
    throw new TypeError("invalid_argument");
  }

  /** {@link Located} */
  static alphanumeric(value: string): boolean {
    return /^[0-9a-zA-Z]{3,8}(?:-[0-9a-zA-Z]{3,8})*$/.test(value);
  }

  get(name: string): unknown {
    return Reflect.get(this.object, name);
  }

  /** {@link Located} */
  static toText(value: unknown): string {
    if (typeof value === "symbol") throw new TypeError("Cannot convert a Symbol value to a string");
    return String(value);
  }

  /** {@link Located} */
  string<T extends string>(name: string, values: readonly T[], fallback: T): T;
  string<T extends string>(name: string, values: readonly T[], fallback?: T): T | undefined;
  string<T extends string>(name: string, values: readonly T[], fallback?: T): T | undefined {
    const value = this.get(name);
    if (value === undefined) return fallback;
    const text = Options.toText(value);
    for (const allowed of values) {
      if (allowed === text) return allowed;
    }
    throw new RangeError(`Value ${text} out of range for ${this.method} options property ${name}`);
  }

  /** {@link Located} */
  text(name: string): string | undefined {
    const value = this.get(name);
    return value === undefined ? undefined : Options.toText(value);
  }

  boolean(name: string): boolean | undefined {
    const value = this.get(name);
    return value === undefined ? undefined : Boolean(value);
  }

  /** {@link Located} */
  number(name: string, min: number, max: number, fallback: number): number;
  number(name: string, min: number, max: number, fallback?: number): number | undefined;
  number(name: string, min: number, max: number, fallback?: number): number | undefined {
    return Options.range(this.get(name), name, min, max, fallback);
  }

  /** {@link Located} */
  static range(
    value: unknown,
    name: string,
    min: number,
    max: number,
    fallback?: number,
  ): number | undefined {
    if (value === undefined) return fallback;
    const number = Number(value);
    if (Number.isNaN(number) || number < min || number > max) {
      throw new RangeError(`${name} value is out of range.`);
    }
    return Math.floor(number);
  }

  /** {@link Located} */
  either<T extends string>(name: string, values: readonly T[], truthy: T, fallback: T): T | false {
    const value = this.get(name);
    if (value === undefined) return fallback;
    if (value === true) return truthy;
    if (!value) return false;
    const text = Options.toText(value);
    if (text === "true" || text === "false") return fallback;
    for (const allowed of values) {
      if (allowed === text) return allowed;
    }
    throw new RangeError(`Value ${text} out of range for ${this.method} options property ${name}`);
  }
}
