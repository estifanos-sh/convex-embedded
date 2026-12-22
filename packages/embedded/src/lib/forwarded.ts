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
    stand: (q: B) => object,
    read: (built: unknown) => readonly [unknown, V] | undefined,
  ): { value: V; result: T } {
    const result = into((q) => {
      const held = read(callback(stand(q) as unknown as B));
      if (held === undefined) throw hostedError("EMBEDDED_INVALID_ARGUMENT", this.refused);
      const [inner, value] = held;
      this.#value = value;
      return inner as R;
    });
    if (this.#value === undefined)
      throw hostedError("EMBEDDED_INVARIANT", `${this.built} was never built.`);
    return { value: this.#value, result };
  }
}
