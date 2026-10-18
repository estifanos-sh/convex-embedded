import { Convert } from "./convert";

/**
 * A descriptor argument of the JS API's constructors (`MemoryDescriptor`, `TableDescriptor`),
 * read as V8 reads one: each integer property `[EnforceRange] unsigned long`, then checked
 * against its bounds, with V8's texts under `api`.
 */
export class Descriptor {
  constructor(
    readonly object: object,
    readonly api: string,
  ) {}

  /** `initial`, which is required. */
  initial(upper: number): number {
    const value = this.integer("initial");
    if (value === undefined) throw new TypeError(`${this.api}: Property 'initial' is required`);
    if (value > upper) {
      throw new RangeError(
        `${this.api}: Property 'initial': value ${value} is above the upper bound ${upper}`,
      );
    }
    return value;
  }

  /**
   * `address`, the index type: only `"i32"` is run, since wasmi's 64-bit memories and tables
   * are not reached from JavaScript here.
   */
  address(): void {
    const value: unknown = Reflect.get(this.object, "address");
    if (value === undefined) return;
    const address = Convert.string(value);
    if (address === "i32") return;
    if (address === "i64") {
      throw new TypeError(`${this.api}: a 64-bit address is not supported on a device`);
    }
    throw new TypeError(`${this.api}: Unknown address type '${address}'; pass 'i32' or 'i64'`);
  }

  /** `maximum`, between `lower` and `upper`, or `undefined` when absent. */
  maximum(lower: number, upper: number): number | undefined {
    const value = this.integer("maximum");
    if (value === undefined) return undefined;
    if (value < lower) {
      throw new RangeError(
        `${this.api}: Property 'maximum': value ${value} is below the lower bound ${lower}`,
      );
    }
    if (value > upper) {
      throw new RangeError(
        `${this.api}: Property 'maximum': value ${value} is above the upper bound ${upper}`,
      );
    }
    return value;
  }

  /** An integer property, or `undefined` when it is. */
  integer(name: string): number | undefined {
    const value: unknown = Reflect.get(this.object, name);
    if (value === undefined) return undefined;
    return Descriptor.unsigned(value, `${this.api}: Property '${name}'`);
  }

  /** `[EnforceRange] unsigned long`, with V8's texts for `what`. */
  static unsigned(value: unknown, what: string): number {
    const number = Convert.number(value);
    if (!Number.isFinite(number)) {
      throw new TypeError(`${what} must be convertible to a valid number`);
    }
    const integer = Math.trunc(number);
    if (integer < 0) throw new TypeError(`${what} must be non-negative`);
    if (integer > 0xffff_ffff) throw new TypeError(`${what} must be in the unsigned long range`);
    return integer;
  }
}
