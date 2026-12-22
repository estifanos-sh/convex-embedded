import { Rows } from "../../lib/rows";
import type { Known } from "./fragment";
import { type Write, writeOrder } from "./keyed";
import type { Keyed } from "../../../../../docs/spec/fields/log.yaml";

/** {@link Keyed} */
export class Newest {
  readonly #held = new Rows<Write>();

  constructor(
    writes: readonly Write[],
    readonly known: Known,
  ) {
    for (const write of writes) {
      if (!known(write.writer, write.counter)) continue;
      const held = this.#held.get(write.slot, write.key);
      if (held === undefined || writeOrder(held, write) < 0)
        this.#held.set(write.slot, write.key, write);
    }
  }

  get(register: Pick<Write, "slot" | "key">): Write | undefined {
    return this.#held.get(register.slot, register.key);
  }
}
