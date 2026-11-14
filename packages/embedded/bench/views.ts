/**
 * Every text a device showed of a note, kept up to a bound: the identity oracle holds each of
 * them to be a subsequence of the note's final order (`checks.ts`). Past the bound every other
 * kept view is dropped and the sampling stride doubles, so what stays is spread over the run.
 */
export class Views {
  static readonly KEPT = 1024;
  readonly #kept = new Set<string>();
  #seen = 0;
  #stride = 1;

  get observed(): number {
    return this.#seen;
  }

  get checked(): number {
    return this.#kept.size;
  }

  add(shown: string): void {
    this.#seen += 1;
    if (this.#seen % this.#stride !== 0 || this.#kept.has(shown)) return;
    this.#kept.add(shown);
    if (this.#kept.size <= Views.KEPT) return;
    let at = 0;
    for (const held of this.#kept) {
      if (at % 2 === 1) this.#kept.delete(held);
      at += 1;
    }
    this.#stride *= 2;
  }

  /**
   * The kept views whose scalars that `final` also holds do not come in `final`'s order. `order`
   * reads the markers of a text, in order.
   */
  parted(final: string, order: (text: string) => number[]): number {
    const place = new Map<number, number>();
    for (const [at, marker] of order(final).entries()) place.set(marker, at);
    let parted = 0;
    for (const shown of this.#kept) {
      let last = -1;
      for (const marker of order(shown)) {
        const at = place.get(marker);
        if (at === undefined) continue;
        if (at <= last) {
          parted += 1;
          break;
        }
        last = at;
      }
    }
    return parted;
  }
}
