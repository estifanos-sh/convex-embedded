import type { WasmValueType } from "../../engine";
import { Convert } from "./convert";
import { decodeValueType } from "./global";

/**
 * `WebAssembly.Tag`: the type of an exception's payload. wasmi does not run the exception
 * handling proposal, so no module throws or catches one; JavaScript makes and reads them.
 */
export class Tag {
  readonly #parameters: WasmValueType[];

  constructor(type: unknown) {
    const api = "WebAssembly.Tag()";
    if (!Convert.object(type)) throw new TypeError(`${api}: Argument 0 must be a tag type`);
    const parameters: unknown = Reflect.get(type, "parameters");
    if (!Convert.object(parameters)) {
      throw new TypeError(`${api}: Argument 0 must be a tag type with 'parameters'`);
    }
    this.#parameters = Array.from(Tag.#list(parameters), (name, at) => {
      const decoded = decodeValueType(String(name));
      if (decoded === undefined) {
        throw new TypeError(
          `${api}: Argument 0 parameter type at index #${at} must be a value type`,
        );
      }
      return decoded;
    });
  }

  /** A tag's parameter types, or `undefined` for any other value. */
  static decode(value: unknown): WasmValueType[] | undefined {
    return value instanceof Object && #parameters in value ? value.#parameters : undefined;
  }

  static *#list(value: object): Generator<unknown> {
    const length = Number(Reflect.get(value, "length"));
    for (let at = 0; at < length; at += 1) yield Reflect.get(value, at);
  }
}
