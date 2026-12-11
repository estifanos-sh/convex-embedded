import { refuse } from "../clone";
import type { Located } from "../../../../../../docs/spec/runtime/shim.yaml";

/** {@link Located} */
export class Builtins {
  /** {@link Located} */
  static method(target: object, name: PropertyKey, value: unknown): void {
    Object.defineProperty(target, name, {
      value,
      writable: true,
      enumerable: false,
      configurable: true,
    });
  }

  /** {@link Located} */
  static named<T extends object>(target: T, name: string, length: number): T {
    Object.defineProperty(target, "name", { value: name, configurable: true });
    Object.defineProperty(target, "length", { value: length, configurable: true });
    return target;
  }

  static tag(prototype: object, tag: string): void {
    Object.defineProperty(prototype, Symbol.toStringTag, { value: tag, configurable: true });
  }

  /** {@link Located} */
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

  /** {@link Located} */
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

  /** {@link Located} */
  static site(value: unknown): string {
    if (value === null) return "object null";
    if (typeof value === "number" || typeof value === "boolean")
      return `${typeof value} ${String(value)}`;
    if (typeof value === "string") return `string "${value}"`;
    return typeof value;
  }

  /** {@link Located} */
  static incompatible(method: string, value: unknown): TypeError {
    return new TypeError(
      `Method ${method} called on incompatible receiver ${Builtins.receiver(value)}`,
    );
  }
}

/** {@link Located} */
function data(target: object, key: PropertyKey): unknown {
  for (let at: object | null = target; at !== null; at = Reflect.getPrototypeOf(at)) {
    const descriptor = Reflect.getOwnPropertyDescriptor(at, key);
    if (descriptor !== undefined) return "value" in descriptor ? descriptor.value : undefined;
  }
  return undefined;
}
