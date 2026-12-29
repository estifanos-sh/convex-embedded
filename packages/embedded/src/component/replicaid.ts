import type { Contained } from "../../../../docs/spec/patterns.yaml";
/** {@link Contained} */
export class ReplicaId {
  static decode(this: void, input: string): string | undefined {
    return /^[0-9a-f]{32}$/.test(input) && input !== "00000000000000000000000000000000"
      ? input
      : undefined;
  }
}
