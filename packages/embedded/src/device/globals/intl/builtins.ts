import { refuse } from "../clone";

/**
 * How V8 shapes the built-ins it defines (`src/init/bootstrapper.cc`): properties writable,
 * configurable and not enumerable, a prototype's `Symbol.toStringTag`, constructors of a fixed
 * `length` whose `prototype` is fixed, and the receiver its `TypeError`s name.
 */
export class Builtins {
  /** Defines `value` on `target` as V8 defines a built-in method or value. */
  static method(target: object, name: PropertyKey, value: unknown): void {
    Object.defineProperty(target, name, {
      value,
      writable: true,
      enumerable: false,
      configurable: true,
    });
  }

  /** Sets `function`'s `name` and `length` as a built-in's. */
  static named<T extends object>(target: T, name: string, length: number): T {
    Object.defineProperty(target, "name", { value: name, configurable: true });
    Object.defineProperty(target, "length", { value: length, configurable: true });
    return target;
  }

  static tag(prototype: object, tag: string): void {
    Object.defineProperty(prototype, Symbol.toStringTag, { value: tag, configurable: true });
  }

  /**
   * The constructor `name` an application sees for `implementation`, which it constructs with
   * `context` before the application's arguments and with `new.target`'s prototype (so subclasses
   * work); when `callable` it is also called without `new` as the legacy `Intl` constructors are,
   * otherwise it refuses as V8 does.
   */
  static define<C>(
    implementation: new (context: C, ...args: unknown[]) => object,
    context: C,
    name: string,
    length: number,
    callable: boolean,
    prefix = "Intl.",
  ): (...args: unknown[]) => object {
    const constructor = function (this: unknown, ...args: unknown[]): object {
      if (new.target === undefined && !callable) {
        throw new TypeError(`Constructor ${prefix}${name} requires 'new'`);
      }
      return Reflect.construct(implementation, [context, ...args], new.target ?? constructor);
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

  /**
   * A value as V8's `Object::NoSideEffectsToString` writes it into a message: `#<Name>` for an
   * object whose `toString` is `Object.prototype.toString` and whose constructor has a name, else
   * `[object Tag]` with its `Symbol.toStringTag`.
   */
  static receiver(value: unknown): string {
    if (typeof value === "string") return value;
    if (typeof value === "symbol") return value.toString();
    if (typeof value === "function") return Function.prototype.toString.call(value);
    if (typeof value !== "object" || value === null) return String(value);
    if (data(value, "toString") === Object.prototype.toString) {
      const constructor = data(value, "constructor");
      const name = typeof constructor === "function" ? data(constructor, "name") : undefined;
      if (typeof name === "string" && name !== "") return `#<${name}>`;
    }
    const tag = data(value, Symbol.toStringTag);
    if (typeof tag === "string") return `[object ${tag}]`;
    return Object.prototype.toString.call(value);
  }

  /** A value as V8's `RenderCallSite` names one it has no source text for: its type, and a primitive's value. */
  static site(value: unknown): string {
    if (value === null) return "object null";
    if (typeof value === "number" || typeof value === "boolean")
      return `${typeof value} ${String(value)}`;
    if (typeof value === "string") return `string "${value}"`;
    return typeof value;
  }

  /** V8's `TypeError` for a method called on a receiver that is not its class's. */
  static incompatible(method: string, value: unknown): TypeError {
    return new TypeError(
      `Method ${method} called on incompatible receiver ${Builtins.receiver(value)}`,
    );
  }
}

/** V8's `JSReceiver::GetDataProperty`: a data property along the prototype chain, never a getter's. */
function data(target: object, key: PropertyKey): unknown {
  for (let at: object | null = target; at !== null; at = Reflect.getPrototypeOf(at)) {
    const descriptor = Reflect.getOwnPropertyDescriptor(at, key);
    if (descriptor !== undefined) return "value" in descriptor ? descriptor.value : undefined;
  }
  return undefined;
}
