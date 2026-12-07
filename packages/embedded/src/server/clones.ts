import type { Projected } from "../../../../docs/spec/sync/peers.yaml";

/** What a capture's proxy answers with the value it wraps, counting the read a clone makes. */
export const PLAIN: unique symbol = Symbol("plain");

/**
 * {@link Projected}: `structuredClone` while a capture's handler runs. Convex's refuses a `Proxy`
 * (`udf-runtime/src/02_structured_clone.ts` hands the value to V8's serializer), so a room row or
 * page array the capture hands clones as the plain value it wraps, the proxy counting the clone a
 * read of all of it; every other value reaches Convex's own clone as the handler passed it. Open
 * while a run's handler is, the global put back at its close.
 */
export class Clones {
  /** Convex's own clone while this scope's stands in for it. */
  #held: object | undefined;

  open(): void {
    const held: unknown = Reflect.get(globalThis, "structuredClone");
    if (typeof held !== "function" || Reflect.get(held, PLAIN) === true) return;
    this.#held = held;
    const clone = (value: unknown, options?: StructuredSerializeOptions): unknown =>
      Reflect.apply(held, globalThis, [Clones.#plain(value, new Map()), options]);
    Object.defineProperty(clone, PLAIN, { value: true });
    Reflect.set(globalThis, "structuredClone", clone);
  }

  close(): void {
    if (this.#held === undefined) return;
    Reflect.set(globalThis, "structuredClone", this.#held);
    this.#held = undefined;
  }

  /** `value` with each capture proxy in it its plain value: an array or plain object holding one
   * copied, every other value itself, so a value no proxy reaches clones as it would. */
  static #plain(this: void, value: unknown, seen: Map<object, unknown>): unknown {
    if (typeof value !== "object" || value === null) return value;
    const held = seen.get(value);
    if (held !== undefined) return held;
    seen.set(value, value);
    const wrapped: unknown = Reflect.get(value, PLAIN);
    const source: object = typeof wrapped === "object" && wrapped !== null ? wrapped : value;
    let out: unknown = source;
    if (Array.isArray(source)) {
      const items: unknown[] = source.map((item: unknown) => Clones.#plain(item, seen));
      if (items.some((item, at) => item !== source[at])) out = items;
    } else {
      const prototype: unknown = Object.getPrototypeOf(source);
      if (prototype === Object.prototype || prototype === null) {
        const entries = Object.entries(source);
        const plain = entries.map(([key, item]) => [key, Clones.#plain(item, seen)] as const);
        if (plain.some(([, item], at) => item !== entries[at]?.[1]))
          out = Object.fromEntries(plain);
      }
    }
    seen.set(value, out);
    return out;
  }
}
