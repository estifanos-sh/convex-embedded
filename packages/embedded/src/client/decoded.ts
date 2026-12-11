import type { Spot } from "../lib/reader";
import type { Minted } from "../../../../docs/spec/runtime/client.yaml";

/** {@link Minted} */
export class Decoded {
  constructor(
    readonly value: unknown,
    readonly spots: readonly Spot[],
  ) {}
}
