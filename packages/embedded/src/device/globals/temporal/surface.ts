import { refuse } from "../clone";
import { Builtins } from "../intl/builtins";

/** A getter V8 installs: its property, and the method its receiver check names. */
export type Getter = [name: string, check: string];

/**
 * How V8 lays out a Temporal class (`src/init/bootstrapper.cc` `InitializeTemporal`): a
 * constructor that refuses a call without `new`, its static functions, and a prototype holding
 * its getters and then its methods in V8's order, each of V8's `length`.
 */
export class Surface {
  /**
   * The constructor an application sees for `implementation`, made with `context` before the
   * application's arguments and `new.target`'s prototype; called without `new` it refuses as V8
   * does, naming `refused` (V8 names `PlainYearMonth` for `PlainMonthDay`).
   */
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

  /** A static function of the constructor. */
  static statics(
    constructor: object,
    functions: Array<[string, number, (...args: unknown[]) => unknown]>,
  ): void {
    for (const [name, length, body] of functions) {
      Builtins.method(constructor, name, Builtins.named(body, name, length));
    }
  }

  /**
   * Lays out `prototype`: `getters` (each read through `read`), then the class's own methods
   * reordered as `methods` lists them with V8's lengths, then its `Symbol.toStringTag`.
   */
  static layout(
    prototype: object,
    tag: string,
    getters: Getter[],
    read: (self: unknown, check: string, name: string) => unknown,
    methods: Array<[string, number]>,
  ): void {
    const own = new Map<string, unknown>();
    for (const [name] of methods) {
      own.set(name, Reflect.get(prototype, name));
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
}
