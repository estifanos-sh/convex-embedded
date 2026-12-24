import { Domain } from "../../lib/domain";
import { Hex } from "../../lib/hex";
import { Sip } from "../../lib/sip";
import { Writer as Bytes } from "../../lib/writer";
import type { HeldField } from "../../server/batch";
import type { Version } from "./version";
import type { Issued } from "../../../../../docs/spec/fields/log.yaml";

/** {@link Issued} */
export class Imprint {
  readonly #sip: Sip;

  constructor(seed: string) {
    this.#sip = new Sip(Domain.VERSION_KEY, seed);
  }

  /** {@link Issued} */
  rows(rows: HeldField["rows"]): ArrayBuffer {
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
  version(from: Version, index: number, rows: ArrayBuffer, wrote: Uint8Array): string {
    const out = new Bytes();
    out.count(from.counter);
    out.bytes(Hex.decode(from.nonce) ?? new Uint8Array());
    out.u32(index);
    out.bytes(new Uint8Array(rows));
    out.bytes(wrote);
    return Hex.encode(this.#sip.hash(out.finish()));
  }
}
