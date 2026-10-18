import { SuspendError } from "./errors";
import { Store } from "./store";

/**
 * `WebAssembly.Suspending` and `WebAssembly.promising`, the JS promise integration: an import
 * that answers a promise suspends the WebAssembly that called it until the promise settles. The
 * engine runs WebAssembly on its own stack, which it cannot suspend, so an import that answers a
 * promise throws a `SuspendError`; one that answers any other value returns it.
 */
export class Suspending {
  readonly #callable: (...args: unknown[]) => unknown;

  constructor(callable: unknown) {
    if (typeof callable !== "function") {
      throw new TypeError("WebAssembly.Suspending(): Argument 0 must be a function");
    }
    this.#callable = (...args) => {
      const answered: unknown = Reflect.apply(callable, undefined, args);
      if (answered instanceof Promise) {
        throw new SuspendError("trying to suspend JS frames");
      }
      return answered;
    };
  }

  /** The function a suspending import calls, or `undefined` for any other value. */
  static decode(value: unknown): ((...args: unknown[]) => unknown) | undefined {
    return value instanceof Object && #callable in value ? value.#callable : undefined;
  }

  /** `WebAssembly.promising(exported)`: a function answering a promise of the export's result. */
  static promising(exported: unknown): (...args: unknown[]) => Promise<unknown> {
    if (typeof exported !== "function" || Store.current.exported(exported) === undefined) {
      throw new TypeError(
        "WebAssembly.promising(): Argument 0 must be a WebAssembly exported function",
      );
    }
    return (...args) => new Promise((resolve) => resolve(Reflect.apply(exported, undefined, args)));
  }
}
