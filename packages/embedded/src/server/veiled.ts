import type { Unindexed } from "../../../../docs/spec/fields/sealed.yaml";

/** {@link Unindexed} */
export class Veiled {
  static decode(this: void, value: unknown): ArrayBuffer | undefined {
    return value instanceof ArrayBuffer ? value : undefined;
  }
}
