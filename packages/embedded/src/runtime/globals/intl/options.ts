/**
 * An options argument as ECMA-402 reads it, with V8's texts for what it refuses
 * (`src/objects/option-utils.cc`): each property is read once, when its turn comes, in the order
 * the constructor reads it.
 */
export class Options {
  constructor(
    readonly object: object,
    readonly method: string,
  ) {}

  /** ECMA-402's `CoerceOptionsToObject`: `undefined` reads as no options, a primitive as its object. */
  static coerce(value: unknown, method: string): Options {
    if (value === undefined) return new Options(Object.create(null), method);
    if (value === null) throw new TypeError(`${method} called on null or undefined`);
    return new Options(Object(value), method);
  }

  /** ECMA-402's `GetOptionsObject`: `undefined` reads as no options; a primitive is refused. */
  static object(value: unknown, method: string): Options {
    if (value === undefined) return new Options(Object.create(null), method);
    if ((typeof value === "object" && value !== null) || typeof value === "function") {
      return new Options(value, method);
    }
    throw new TypeError("invalid_argument");
  }

  /** A `type` sequence of 3 to 8 alphanumerics each, as a collation or numbering system is written. */
  static alphanumeric(value: string): boolean {
    return /^[0-9a-zA-Z]{3,8}(?:-[0-9a-zA-Z]{3,8})*$/.test(value);
  }

  get(name: string): unknown {
    return Reflect.get(this.object, name);
  }

  /** ECMA-262's `ToString`, which refuses a symbol. */
  static toText(value: unknown): string {
    if (typeof value === "symbol") throw new TypeError("Cannot convert a Symbol value to a string");
    return String(value);
  }

  /** A string option of `values`, or `fallback` when it is `undefined`. */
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

  /** A string option of any value, or `undefined`. */
  text(name: string): string | undefined {
    const value = this.get(name);
    return value === undefined ? undefined : Options.toText(value);
  }

  boolean(name: string): boolean | undefined {
    const value = this.get(name);
    return value === undefined ? undefined : Boolean(value);
  }

  /** ECMA-402's `GetNumberOption`: an integer in `[min, max]`, or `fallback`. */
  number(name: string, min: number, max: number, fallback: number): number;
  number(name: string, min: number, max: number, fallback?: number): number | undefined;
  number(name: string, min: number, max: number, fallback?: number): number | undefined {
    return Options.range(this.get(name), name, min, max, fallback);
  }

  /** ECMA-402's `DefaultNumberOption`. */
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

  /**
   * ECMA-402's `GetBooleanOrStringNumberFormatOption`: `true` reads as `truthy`, a false value as
   * `false`, `"true"` and `"false"` as `fallback`, and any other string must be one of `values`.
   */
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
