import { Bytes } from "../component/sequenced/bytes";
import { Hasher, Hex } from "./digest";
import { Keyed } from "./domain";
import type { Capability } from "../../../../docs/spec/fields/disclosure.yaml";

/** {@link Capability}: a capability, the first 16 bytes of the keyed seal of its three parts. */
export class Seal {
  /** Bytes a capability or a handle keeps of its seal. */
  static readonly BYTES = 16;

  readonly #hasher: Hasher;

  constructor(key: Uint8Array) {
    this.#hasher = Hasher.keyed(Keyed.CAPABILITY, key);
  }

  cap(identity: string | undefined, field: string, upTo: bigint): string {
    return Hex.encode(
      this.#hasher
        .copy()
        .text(identity ?? "")
        .text(field)
        .fixed(Bytes.u64(upTo))
        .finish()
        .subarray(0, Seal.BYTES),
    );
  }
}
