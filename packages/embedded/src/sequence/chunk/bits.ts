/**
 * A set of places `0..n` as one bit a place, which a diff marks the entries it reached in: n/8
 * bytes, where a table of the entries themselves would be a word or more each.
 * `crates/sequence/src/chunk/bits.rs` is the same.
 */
export class Bits {
  readonly #words: Uint32Array;

  constructor(n: number) {
    this.#words = new Uint32Array(Math.ceil(n / 32));
  }

  get(at: number): boolean {
    return ((this.#words[at >>> 5] ?? 0) & (1 << (at & 31))) !== 0;
  }

  /** Marks `at`, answering whether it was marked before. */
  set(at: number): boolean {
    const word = this.#words[at >>> 5];
    if (word === undefined) return false;
    const bit = 1 << (at & 31);
    this.#words[at >>> 5] = word | bit;
    return (word & bit) !== 0;
  }
}
