import type { Known } from "./fragment";
import { Registers, type Write } from "./keyed";
import type { Keyed } from "../../../../../docs/spec/fields/log.yaml";

/** {@link Keyed} */
export class Newest {
  readonly #held = new Map<string, Write>();

  constructor(
    writes: readonly Write[],
    readonly known: Known,
  ) {
    for (const write of writes) {
      if (!known(write.writer, write.counter)) continue;
      const at = Newest.#at(write);
      const held = this.#held.get(at);
      if (held === undefined || Registers.order(held, write) < 0) this.#held.set(at, write);
    }
  }

  get(register: Pick<Write, "slot" | "key">): Write | undefined {
    return this.#held.get(Newest.#at(register));
  }

  static #at(this: void, { slot, key }: Pick<Write, "slot" | "key">): string {
    return `${slot}\u0000${key}`;
  }
}
