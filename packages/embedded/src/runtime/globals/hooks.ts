import type { NativeContext } from "../engine";
import type { Globals } from "./globals";
import type { Continued } from "../../../../../docs/spec/runtime/shim.yaml";

/** {@link Continued} */
export class Hooks {
  constructor(readonly globals: Globals) {}

  install(): void {
    const native: NativeContext = this.globals.engine.natives.context;

    /** {@link Continued} */
    class Frame {
      constructor(readonly stores: ReadonlyMap<object, unknown>) {}
    }

    const current = (): Frame | undefined => {
      const held = native.get();
      return held instanceof Frame ? held : undefined;
    };
    const enter = (frame: Frame | undefined): void => {
      native.set(frame);
    };
    const copy = (frame: Frame | undefined): Map<object, unknown> => new Map(frame?.stores);

    class AsyncLocalStorage {
      #disabled = false;

      static bind(fn: unknown): (...args: unknown[]) => unknown {
        if (typeof fn !== "function") throw new TypeError("fn must be a function");
        const snapshot = AsyncLocalStorage.snapshot();
        return (...args: unknown[]) => snapshot(fn, ...args);
      }

      static snapshot(): (fn: unknown, ...args: unknown[]) => unknown {
        const frame = current();
        return (fn: unknown, ...args: unknown[]): unknown => {
          const previous = current();
          enter(frame);
          try {
            return call(fn, undefined, args);
          } finally {
            enter(previous);
          }
        };
      }

      enterWith(store: unknown): void {
        this.#disabled = false;
        const frame = current();
        if (frame?.stores.has(this) && Object.is(frame.stores.get(this), store)) return;
        const stores = copy(frame);
        stores.set(this, store);
        enter(new Frame(stores));
      }

      exit(callback: unknown, ...args: unknown[]): unknown {
        return this.run(undefined, callback, ...args);
      }

      run(store: unknown, callback: unknown, ...args: unknown[]): unknown {
        const wasDisabled = this.#disabled;
        this.#disabled = false;
        const previous = current();
        if (
          !wasDisabled &&
          previous?.stores.has(this) &&
          Object.is(previous.stores.get(this), store)
        ) {
          return call(callback, undefined, args);
        }
        const stores = copy(previous);
        stores.set(this, store);
        enter(new Frame(stores));
        try {
          return call(callback, undefined, args);
        } finally {
          enter(previous);
        }
      }

      disable(): void {
        if (this.#disabled) return;
        this.#disabled = true;
        const frame = current();
        if (frame?.stores.has(this)) {
          const stores = copy(frame);
          stores.delete(this);
          enter(stores.size > 0 ? new Frame(stores) : undefined);
        }
      }

      getStore(): unknown {
        if (this.#disabled) return undefined;
        return current()?.stores.get(this);
      }
    }

    class AsyncResource {
      readonly type: string;
      #frame: Frame | undefined;

      constructor(type: unknown, _options?: unknown) {
        if (typeof type !== "string") throw new TypeError("type must be a string");
        this.type = type;
        this.#frame = current();
      }

      runInAsyncScope(fn: unknown, thisArg?: unknown, ...args: unknown[]): unknown {
        const previous = current();
        enter(this.#frame);
        try {
          return applied(fn, thisArg, args);
        } finally {
          enter(previous);
        }
      }

      bind(fn: unknown, thisArg?: unknown): (...args: unknown[]) => unknown {
        if (typeof fn !== "function") throw new TypeError("fn must be a function");
        const frame = this.#frame;
        return function (this: unknown, ...args: unknown[]): unknown {
          const previous = current();
          enter(frame);
          try {
            return applied(fn, thisArg ?? this, args);
          } finally {
            enter(previous);
          }
        };
      }

      static bind(fn: unknown, type?: unknown, thisArg?: unknown): (...args: unknown[]) => unknown {
        const named = typeof fn === "function" ? fn.name : undefined;
        return new AsyncResource(type || named || "bound-anonymous-fn").bind(fn, thisArg);
      }
    }

    for (const [name, value] of [
      ["AsyncLocalStorage", AsyncLocalStorage],
      ["AsyncResource", AsyncResource],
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

/** {@link Continued} */
const call = (fn: unknown, thisArg: unknown, args: unknown[]): unknown => {
  if (typeof fn !== "function") throw new TypeError(`${typeof fn} is not a function`);
  return Reflect.apply(fn, thisArg, args);
};

/** {@link Continued} */
const applied = (fn: unknown, thisArg: unknown, args: unknown[]): unknown => {
  if (fn === undefined || fn === null) {
    throw new TypeError(`Cannot read properties of ${String(fn)} (reading 'apply')`);
  }
  const method: unknown = Reflect.get(Object(fn), "apply");
  if (typeof method !== "function") throw new TypeError("fn.apply is not a function");
  return Reflect.apply(method, fn, [thisArg, args]);
};
