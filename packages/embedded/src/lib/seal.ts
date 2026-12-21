import { u64 } from "../component/sequenced/bytes";
import { Hasher, Hex } from "./digest";
import { Keyed } from "./domain";
import type { Capability } from "../../../../docs/spec/fields/disclosure.yaml";
import type { Reduced } from "../../../../docs/spec/sync/pages.yaml";

/** {@link Capability} */
export class Seal {
  /** {@link Capability} */
  static readonly BYTES = 16;

  readonly #hasher: Hasher;

  constructor(key: Uint8Array | Hasher) {
    this.#hasher = key instanceof Hasher ? key : Hasher.keyed(Keyed.CAPABILITY, key);
  }

  /** {@link Reduced} */
  row(identity: string | undefined, row: { readonly table: string; readonly rowId: string }): Seal {
    return new Seal(
      this.#hasher
        .copy()
        .text(identity ?? "")
        .text(row.table)
        .text(row.rowId),
    );
  }

  field(name: string, upTo: bigint): string {
    return Hex.encode(
      this.#hasher.copy().text(name).fixed(u64(upTo)).finish().subarray(0, Seal.BYTES),
    );
  }

  cap(
    identity: string | undefined,
    owner: { readonly table: string; readonly rowId: string; readonly name: string },
    upTo: bigint,
  ): string {
    return this.row(identity, owner).field(owner.name, upTo);
  }
}
