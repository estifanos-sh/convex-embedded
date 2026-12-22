import { u64 } from "../component/sequenced/bytes";
import { digest } from "../component/chunked/version";
import type { Value } from "convex/values";
import { Hasher, Hex } from "./digest";
import { Keyed } from "./domain";
import type { Capability } from "../../../../docs/spec/fields/disclosure.yaml";
import type { Reduced } from "../../../../docs/spec/sync/pages.yaml";

/** {@link Capability} */
export class Seal {
  /** {@link Capability} */
  static readonly BYTES = 16;

  readonly #hasher: Hasher;
  /** {@link Capability} */
  #work: Hasher | undefined;
  /** {@link Capability} */
  readonly #sealed = new Uint8Array(32);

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

  /** {@link Capability} */
  tag(name: string, upTo: bigint, disclosed: string): string {
    const work = this.#hasher.copy(this.#work);
    this.#work = work;
    work.text(name).fixed(u64(upTo)).text(disclosed).finish(this.#sealed);
    return Hex.encode(this.#sealed.subarray(0, Seal.BYTES));
  }

  /** {@link Capability} */
  field(name: string, upTo: bigint, disclosed: string): string {
    return `${this.tag(name, upTo, disclosed)}${disclosed}`;
  }

  /** {@link Capability} */
  static held(this: void, tag: string, handed: Value): string {
    return `${tag}${digest(handed)}`;
  }

  /** {@link Capability} */
  static disclosed(this: void, cap: string): string {
    return cap.slice(2 * Seal.BYTES);
  }

  cap(
    identity: string | undefined,
    owner: { readonly table: string; readonly rowId: string; readonly name: string },
    upTo: bigint,
    disclosed: string,
  ): string {
    return this.row(identity, owner).field(owner.name, upTo, disclosed);
  }
}
