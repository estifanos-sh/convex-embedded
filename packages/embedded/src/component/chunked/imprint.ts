import { Domain } from "../../lib/domain";
import { Hex } from "../../lib/hex";
import { Sip } from "../../lib/sip";
import { Writer as Bytes } from "../../lib/writer";
import type { HeldField } from "../../lib/write";
import type { Version } from "./version";
import type { Issued } from "../../../../../docs/spec/fields/log.yaml";

/** {@link Issued} */
export class Imprint {
  readonly #sip: Sip;

  constructor(seed: string) {
    this.#sip = new Sip(Domain.VERSION_KEY, seed);
  }

  /** {@link Issued} */
  rows(rows: HeldField["rows"][number]): ArrayBuffer {
    const out = new Bytes();
    out.count(rows.length);
    for (const { address, row } of rows) {
      out.count(address.length);
      for (const key of address) out.str(key);
      out.bytes(new Uint8Array(row));
    }
    return this.#sip.hash(out.finish()).slice().buffer;
  }

  /** {@link Issued} */
  version(from: Version, index: number, rows: readonly ArrayBuffer[], wrote: Uint8Array): string {
    const begun = new Bytes();
    begun.count(from.counter);
    begun.bytes(Hex.decode(from.nonce) ?? new Uint8Array());
    begun.u32(index);
    let run = this.#sip.hash(begun.finish());
    for (const each of rows) run = this.#linked(run, new Uint8Array(each));
    const last = new Bytes();
    last.count(rows.length);
    last.raw(wrote);
    return Hex.encode(this.#linked(run, last.finish()));
  }

  #linked(run: Uint8Array, next: Uint8Array): Uint8Array {
    const out = new Bytes();
    out.bytes(run);
    out.bytes(next);
    return this.#sip.hash(out.finish());
  }
}
