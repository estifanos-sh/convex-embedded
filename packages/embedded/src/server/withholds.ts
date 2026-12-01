import type { Withholds } from "../../../../docs/spec/sync/pages.yaml";

/**
 * {@link Withholds}: the count of a run's withheld rows and the sum of their fingerprints modulo
 * 2⁶⁴, as two 32-bit words, each row once however often the run read it, as the device holds its
 * page's fingerprints as a set; `unknown` once a withheld row is not among those the read names,
 * which leaves every fingerprint in the answer.
 */
export class WithheldSum {
  readonly #added = new Set<string>();
  #count = 0;
  #high = 0;
  #low = 0;
  #whole = true;

  /** Adds the fingerprint at byte `at` of `prints`, the row `member`'s. */
  add(member: string, prints: DataView, at: number): void {
    if (this.#added.has(member)) return;
    this.#added.add(member);
    const low = this.#low + prints.getUint32(at + 4);
    this.#low = low >>> 0;
    this.#high = (this.#high + prints.getUint32(at) + (low > 0xffff_ffff ? 1 : 0)) >>> 0;
    this.#count += 1;
  }

  unknown(): void {
    this.#whole = false;
  }

  /** Whether the read names these withheld rows: some, each among its fingerprints, summing so. */
  names(named: ArrayBuffer | undefined): boolean {
    if (!this.#whole || this.#count === 0 || named?.byteLength !== 12) return false;
    const view = new DataView(named);
    return (
      view.getUint32(0) === this.#count &&
      view.getUint32(4) === this.#high &&
      view.getUint32(8) === this.#low
    );
  }

  encode(): ArrayBuffer {
    const view = new DataView(new ArrayBuffer(12));
    view.setUint32(0, this.#count);
    view.setUint32(4, this.#high);
    view.setUint32(8, this.#low);
    return view.buffer;
  }
}
