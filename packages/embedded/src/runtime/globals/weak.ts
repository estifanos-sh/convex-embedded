import type { Globals } from "./globals";
import { intrinsic } from "./intrinsic";
import type { Strong } from "../../../../../docs/spec/runtime/shim.yaml";

const OriginalTypeError = TypeError;
const OriginalWeakSet = WeakSet;
const add = intrinsic(WeakSet.prototype, "add", "value");
const remove = intrinsic(WeakSet.prototype, "delete", "value");
const keyFor = Symbol.keyFor;

/** {@link Strong} */
const weak = (value: unknown): WeakKey | undefined => {
  if ((typeof value === "object" && value !== null) || typeof value === "function") return value;
  // docs/spec/runtime/shim.yaml, Strong
  if (typeof value === "symbol" && keyFor(value) === undefined) return value;
  return undefined;
};

/** {@link Strong} */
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

/** {@link Strong} */
class FinalizationRegistry {
  #tokens: WeakSet<WeakKey> = new OriginalWeakSet();

  constructor(cleanup: unknown) {
    if (typeof cleanup !== "function") throw new OriginalTypeError("cleanup must be callable");
  }

  // docs/spec/runtime/shim.yaml, Strong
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
  // docs/spec/runtime/shim.yaml, Defined
  Object.defineProperty(type, "name", { value: name });
  Object.defineProperty(type.prototype, Symbol.toStringTag, {
    value: name,
    enumerable: false,
    writable: false,
    configurable: true,
  });
}

/** {@link Strong} */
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
