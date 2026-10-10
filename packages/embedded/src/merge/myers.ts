/** One step of an edit script: the base scalar at `at` removed, or `scalar` inserted there. */
export interface Edit {
  readonly at: number;
  readonly remove: boolean;
  readonly scalar: number;
}

/**
 * Myers' greedy diff of two scalar windows, in space linear in them. The forward search keeps one
 * array of furthest-reaching points, as the textbook algorithm does; the edit script is the one
 * its backtrack through every round's band would read, recovered instead by divide and conquer
 * over rounds: a segment of rounds is searched again from the band its first round left, carrying
 * each diagonal's ancestor at the segment's middle round, which names the path's diagonal there.
 * Only the bands of the segments being split are held, one a level, so the space is the windows
 * and `O(D log D)` for the bands, and the time the search's `O(log D)` times over.
 */
export class Myers {
  readonly #removed: Uint32Array;
  readonly #inserted: Uint32Array;
  readonly #rounds: number;
  /** Where diagonal 0 sits in `#v`: past every diagonal a round within the budget reaches. */
  readonly #max: number;
  readonly #v: Int32Array;
  readonly #budget: number;

  /**
   * @param budget The comparisons the search may spend. Round `d` spends at least `d + 1`, and a
   * round starts only while the rounds before it spent no more than the budget, so no round past
   * `√(2·budget) + 1` runs: the array of furthest points is sized to that, not to the windows.
   */
  constructor(removed: Uint32Array, inserted: Uint32Array, budget: number) {
    this.#removed = removed;
    this.#inserted = inserted;
    this.#budget = budget;
    this.#rounds = removed.length + inserted.length;
    this.#max = Math.min(this.#rounds, Math.floor(Math.sqrt(2 * budget)) + 2) + 1;
    this.#v = new Int32Array(2 * this.#max + 1);
  }

  /**
   * The edit script, or `undefined` once the search spends more than its budget in comparisons by the
   * end of a round that did not reach the end: the same rounds, comparisons and choices as a
   * backtrack through every round's band.
   */
  script(): Edit[] | undefined {
    const n = this.#removed.length;
    const m = this.#inserted.length;
    const v = this.#v;
    const max = this.#max;
    const budget = this.#budget;
    let first: Int32Array | undefined;
    let spent = 0;
    for (let d = 0; d <= this.#rounds; d += 1) {
      for (let k = -d; k <= d; k += 2) {
        const down = k === -d || (k !== d && (v[k - 1 + max] ?? 0) < (v[k + 1 + max] ?? 0));
        let x = down ? (v[k + 1 + max] ?? 0) : (v[k - 1 + max] ?? 0) + 1;
        let y = x - k;
        while (x < n && y < m && this.#removed[x] === this.#inserted[y]) {
          x += 1;
          y += 1;
          spent += 1;
        }
        spent += 1;
        v[k + max] = x;
        if (x >= n && y >= m) {
          const edits: Edit[] = [];
          if (d > 0 && first !== undefined) this.#solve(0, first, d, k, edits);
          return edits;
        }
      }
      if (d === 0) first = v.slice(max, max + 1);
      if (spent > budget) return undefined;
    }
    return undefined;
  }

  /**
   * The edits of rounds `a + 1 ..= b` on the path that reaches diagonal `kb` in round `b`, given
   * `band`, round `a`'s points on diagonals `-a ..= a`.
   */
  #solve(a: number, band: Int32Array, b: number, kb: number, edits: Edit[]): void {
    if (b === a + 1) {
      const down = kb === -b || (kb !== b && (band[kb - 1 + a] ?? 0) < (band[kb + 1 + a] ?? 0));
      const previous = down ? kb + 1 : kb - 1;
      const at = band[previous + a] ?? 0;
      edits.push({ at, remove: !down, scalar: down ? (this.#inserted[at - previous] ?? 0) : 0 });
      return;
    }
    const middle = (a + b) >> 1;
    const { band: halfway, diagonal } = this.#middle(a, band, middle, b, kb);
    this.#solve(a, band, middle, diagonal, edits);
    this.#solve(middle, halfway, b, kb, edits);
  }

  /**
   * Rounds `a + 1 ..= b` searched again from `band`: round `middle`'s band, and the diagonal in
   * round `middle` of the path that reaches `kb` in round `b`. Each round reads only the diagonals
   * of the other parity within the last round's band, so the arrays update in place.
   */
  #middle(
    a: number,
    band: Int32Array,
    middle: number,
    b: number,
    kb: number,
  ): { band: Int32Array; diagonal: number } {
    const n = this.#removed.length;
    const m = this.#inserted.length;
    const v = this.#v;
    const max = this.#max;
    v.set(band, max - a);
    const ancestor = new Int32Array(2 * b + 1);
    let halfway = band;
    for (let d = a + 1; d <= b; d += 1) {
      for (let k = -d; k <= d; k += 2) {
        const down = k === -d || (k !== d && (v[k - 1 + max] ?? 0) < (v[k + 1 + max] ?? 0));
        const previous = down ? k + 1 : k - 1;
        let x = down ? (v[k + 1 + max] ?? 0) : (v[k - 1 + max] ?? 0) + 1;
        let y = x - k;
        while (x < n && y < m && this.#removed[x] === this.#inserted[y]) {
          x += 1;
          y += 1;
        }
        v[k + max] = x;
        if (d === middle) ancestor[k + b] = k;
        else if (d > middle) ancestor[k + b] = ancestor[previous + b] ?? 0;
      }
      if (d === middle) halfway = v.slice(max - middle, max + middle + 1);
    }
    return { band: halfway, diagonal: ancestor[kb + b] ?? 0 };
  }
}
