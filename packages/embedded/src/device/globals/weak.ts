import type { Globals } from "./globals";
import { intrinsic } from "./intrinsic";

const OriginalTypeError = TypeError;
const OriginalWeakSet = WeakSet;
const add = intrinsic(WeakSet.prototype, "add", "value");
const remove = intrinsic(WeakSet.prototype, "delete", "value");
const keyFor = Symbol.keyFor;

/** `value` as a key a weak collection can hold, or `undefined` (the spec's `CanBeHeldWeakly`). */
const weak = (value: unknown): WeakKey | undefined => {
  if ((typeof value === "object" && value !== null) || typeof value === "function") return value;
  // A registered symbol has no identity of its own and is never collected.
  if (typeof value === "symbol" && keyFor(value) === undefined) return value;
  return undefined;
};

/** A `WeakRef` that holds its target strongly: collection is a decision Convex keeps from a run. */
class WeakRef {
  #target: WeakKey;

  constructor(target: unknown) {
    const held = weak(target);
    if (held === undefined) throw new OriginalTypeError("target must be an object");
    this.#target = held;
  }

  deref(): WeakKey {
    return this.#target;
  }
}

/** A `FinalizationRegistry` whose cleanup callback is never called. */
class FinalizationRegistry {
  #tokens: WeakSet<WeakKey> = new OriginalWeakSet();

  constructor(cleanup: unknown) {
    if (typeof cleanup !== "function") throw new OriginalTypeError("cleanup must be callable");
  }

  // The token is a rest, so that `register.length` is 2, as the spec's.
  register(target: unknown, heldValue: unknown, ...rest: [unregisterToken?: unknown]): void {
    const tokens = this.#tokens;
    const [unregisterToken] = rest;
    if (weak(target) === undefined) throw new OriginalTypeError("target must be an object");
    if (target === heldValue) throw new OriginalTypeError("target and holdings must not be same");
    if (unregisterToken !== undefined) {
      const token = weak(unregisterToken);
      if (token === undefined) throw new OriginalTypeError("unregisterToken must be an object");
      Reflect.apply(add, tokens, [token]);
    }
  }

  unregister(unregisterToken: unknown): boolean {
    const tokens = this.#tokens;
    const token = weak(unregisterToken);
    if (token === undefined) throw new OriginalTypeError("unregisterToken must be an object");
    return Reflect.apply(remove, tokens, [token]) === true;
  }
}

for (const [type, name] of [
  [WeakRef, "WeakRef"],
  [FinalizationRegistry, "FinalizationRegistry"],
] as const) {
  // The bundler renames a class that shadows a global it reads.
  Object.defineProperty(type, "name", { value: name });
  Object.defineProperty(type.prototype, Symbol.toStringTag, {
    value: name,
    enumerable: false,
    writable: false,
    configurable: true,
  });
}

/**
 * `WeakRef` and `FinalizationRegistry` as Convex's runtime defines them
 * (`udf-runtime/src/00_weakref.ts`): garbage collection is a non-deterministic decision, so a
 * reference is strong and a registry's cleanup never runs.
 */
export class Weak {
  constructor(readonly globals: Globals) {}

  install(): void {
    for (const [name, value] of [
      ["WeakRef", WeakRef],
      ["FinalizationRegistry", FinalizationRegistry],
    ] as const) {
      Object.defineProperty(globalThis, name, {
        value,
        writable: true,
        enumerable: false,
        configurable: true,
      });
    }
  }
}
