import type { Withholds } from "../../../../docs/spec/sync/pages.yaml";

/** {@link Withholds} */
export class WithheldSum {
  readonly #added = new Set<string>();
  #count = 0;
  #high = 0;
  #low = 0;
  #whole = true;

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
