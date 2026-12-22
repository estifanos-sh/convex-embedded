import { hostedError } from "./error";
import type { Convex } from "../../../../docs/spec/principles.yaml";

/** {@link Convex} */
export class Forwarded<V> {
  #value: V | undefined;

  constructor(
    private readonly built: string,
    private readonly refused: string,
  ) {}

  /** {@link Convex} */
  call<B, R, T>(
    callback: (q: B) => R,
    into: (callback: (q: B) => R) => T,
    read: (built: R) => V | undefined,
  ): { value: V; result: T } {
    const result = into((q) => {
      const built = callback(q);
      const value = read(built);
      if (value === undefined) throw hostedError("EMBEDDED_INVALID_ARGUMENT", this.refused);
      this.#value = value;
      return built;
    });
    if (this.#value === undefined)
      throw hostedError("EMBEDDED_INVARIANT", `${this.built} was never built.`);
    return { value: this.#value, result };
  }
}
