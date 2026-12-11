export class Bits {
  readonly #words: Uint32Array;

  constructor(n: number) {
    this.#words = new Uint32Array(Math.ceil(n / 32));
  }

  get(at: number): boolean {
    return ((this.#words[at >>> 5] ?? 0) & (1 << (at & 31))) !== 0;
  }

  set(at: number): boolean {
    const word = this.#words[at >>> 5];
    if (word === undefined) return false;
    const bit = 1 << (at & 31);
    this.#words[at >>> 5] = word | bit;
    return (word & bit) !== 0;
  }
}
