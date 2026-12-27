import { Hasher, Hex } from "./digest";
import { Domain } from "./domain";
import { EmbeddedInvalidArgumentError } from "./error";
import type { Principal } from "../../../../docs/spec/sync/auth/partitions.yaml";

/** {@link Principal} */
export class Partition {
  static encode(this: void, principal: string): string {
    const bytes = new TextEncoder().encode(principal);
    if (new TextDecoder("utf-8", { ignoreBOM: true }).decode(bytes) !== principal)
      throw new EmbeddedInvalidArgumentError("a principal is not well-formed text");
    return `ik_${Hex.encode(new Hasher(Domain.AUTHENTICATED_IDENTITY).bytes(bytes).finish())}`;
  }
}
