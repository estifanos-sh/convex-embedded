/** A class as applications see it: its own keys, and what calling it without `new` does. */
interface Shape {
  /** Its `name`. */
  name: string;
  /** The static methods the JS API defines; the shim's own statics stay hidden. */
  statics: string[];
  /** The `[Symbol.toStringTag]` of its prototype. */
  tag?: string;
  /** Calling it without `new`: V8's `TypeError` text, or `undefined` to construct, as an error. */
  call?: string;
}

/**
 * One of the JS API's classes as V8 shapes it: callable only with `new` (or, for an error, either
 * way), its prototype's methods and accessors enumerable, and only the JS API's static methods
 * visible. The shim keeps using the class itself, whose own statics stay reachable to it.
 */
export class Visible {
  static of<T extends abstract new (...args: never[]) => unknown>(target: T, shape: Shape): T {
    const hidden = (key: string | symbol): boolean =>
      typeof key === "string" &&
      !["length", "name", "prototype"].includes(key) &&
      !shape.statics.includes(key);
    const proxy = new Proxy(target, {
      apply(constructor, _receiver, args: unknown[]) {
        if (shape.call !== undefined) throw new TypeError(shape.call);
        return Reflect.construct(constructor, args);
      },
      get: (constructor, key, receiver) =>
        hidden(key) ? undefined : Reflect.get(constructor, key, receiver),
      has: (constructor, key) => !hidden(key) && Reflect.has(constructor, key),
      ownKeys: (constructor) => Reflect.ownKeys(constructor).filter((key) => !hidden(key)),
      getOwnPropertyDescriptor: (constructor, key) =>
        hidden(key) ? undefined : Reflect.getOwnPropertyDescriptor(constructor, key),
    });
    Object.defineProperty(target, "name", { value: shape.name });
    const prototype: unknown = target.prototype;
    if (prototype instanceof Object) {
      for (const key of Reflect.ownKeys(prototype)) {
        if (key === "constructor") continue;
        const descriptor = Reflect.getOwnPropertyDescriptor(prototype, key);
        if (descriptor !== undefined) {
          Object.defineProperty(prototype, key, { ...descriptor, enumerable: true });
        }
      }
      Object.defineProperty(prototype, "constructor", {
        value: proxy,
        writable: true,
        enumerable: false,
        configurable: true,
      });
      if (shape.tag !== undefined) {
        Object.defineProperty(prototype, Symbol.toStringTag, {
          value: shape.tag,
          writable: false,
          enumerable: false,
          configurable: true,
        });
      }
    }
    for (const key of shape.statics) {
      const descriptor = Reflect.getOwnPropertyDescriptor(target, key);
      if (descriptor !== undefined) {
        Object.defineProperty(target, key, { ...descriptor, enumerable: true });
      }
    }
    return proxy;
  }
}
