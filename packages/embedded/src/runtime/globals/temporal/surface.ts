import { refuse } from "../clone";
import { Builtins } from "../intl/builtins";
import type { Brand } from "./brand";
import type { Laid } from "../../../../../../docs/spec/runtime/shim.yaml";

/** {@link Laid} */
export type Getter = [name: string, check: string];

/** {@link Laid} */
export class Surface {
  /** {@link Laid} */
  static define<C>(
    implementation: new (context: C, ...args: unknown[]) => object,
    context: C,
    name: string,
    length: number,
    refused = name,
  ): (...args: unknown[]) => object {
    const constructor = function (this: unknown, ...args: unknown[]): object {
      if (new.target === undefined) {
        throw new TypeError(`Method invoked on an object that is not Temporal.${refused}.`);
      }
      return Reflect.construct(implementation, [context, ...args], new.target);
    };
    Builtins.named(constructor, name, length);
    Object.defineProperty(constructor, "prototype", {
      value: implementation.prototype,
      writable: false,
      enumerable: false,
      configurable: false,
    });
    Builtins.method(implementation.prototype, "constructor", constructor);
    refuse(implementation.prototype);
    return constructor;
  }

  /** {@link Laid} */
  static statics(
    constructor: object,
    functions: Array<[string, number, (...args: unknown[]) => unknown]>,
  ): void {
    for (const [name, length, body] of functions) {
      Builtins.method(constructor, name, Builtins.named(body, name, length));
    }
  }

  /** {@link Laid} */
  static layout<T extends object>(
    prototype: object,
    tag: string,
    getters: Getter[],
    brand: Brand<T>,
    methods: Array<[string, number]>,
    read: (self: unknown, check: string, name: string) => unknown = (self, check, name) =>
      brand.read(self, check, name),
  ): void {
    const shared = Surface.#shared(brand);
    const own = new Map<string, unknown>();
    for (const [name] of methods) {
      own.set(
        name,
        Object.hasOwn(prototype, name) ? Reflect.get(prototype, name) : Reflect.get(shared, name),
      );
      Reflect.deleteProperty(prototype, name);
    }
    for (const [name, check] of getters) {
      const get = function (this: unknown): unknown {
        return read(this, check, name);
      };
      Object.defineProperty(prototype, name, {
        get: Builtins.named(get, `get ${name}`, 0),
        enumerable: false,
        configurable: true,
      });
    }
    for (const [name, length] of methods) {
      const method = own.get(name);
      if (typeof method === "function")
        Builtins.method(prototype, name, Builtins.named(method, name, length));
    }
    Builtins.tag(prototype, tag);
  }

  /** {@link Laid} */
  static #shared<T extends object>(brand: Brand<T>): object {
    return {
      add(this: unknown, duration: unknown, options: unknown): T {
        return brand.added(this, "add", duration, options);
      },
      subtract(this: unknown, duration: unknown, options: unknown): T {
        return brand.added(this, "subtract", duration, options);
      },
      until(this: unknown, other: unknown, options: unknown): unknown {
        return brand.differ(this, "until", other, options);
      },
      since(this: unknown, other: unknown, options: unknown): unknown {
        return brand.differ(this, "since", other, options);
      },
      equals(this: unknown, other: unknown): unknown {
        return brand.equals(this, other);
      },
      toString(this: unknown, options: unknown): unknown {
        return brand.named(this, options);
      },
      toLocaleString(this: unknown, locales: unknown, options: unknown): unknown {
        return brand.localized(this, locales, options);
      },
      toJSON(this: unknown): unknown {
        return brand.json(this);
      },
      valueOf(): never {
        return brand.unordered();
      },
    };
  }
}
