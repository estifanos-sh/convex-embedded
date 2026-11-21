/**
 * A set of handles as runs `[first, length]`, ascending, apart and never touching: a mark or a
 * range over one insert's text holds one run however long the text.
 */
export class Runs {
  readonly #runs: [number, number][] = [];

  /** The index of the first run starting past `node`. */
  #past(node: number): number {
    let [low, high] = [0, this.#runs.length];
    while (low < high) {
      const middle = (low + high) >>> 1;
      if ((this.#runs[middle]?.[0] ?? 0) <= node) low = middle + 1;
      else high = middle;
    }
    return low;
  }

  #at(node: number): number | undefined {
    const at = this.#past(node) - 1;
    const run = this.#runs[at];
    return run !== undefined && node - run[0] < run[1] ? at : undefined;
  }

  contains(node: number): boolean {
    return this.#at(node) !== undefined;
  }

  add(first: number, length: number): void {
    const end = first + length;
    let low = 0;
    let high = this.#runs.length;
    while (low < high) {
      const middle = (low + high) >>> 1;
      const run = this.#runs[middle];
      if (run !== undefined && run[0] + run[1] < first) low = middle + 1;
      else high = middle;
    }
    const past = this.#past(end);
    const [start, stop] = [this.#runs[low], this.#runs[past - 1]];
    if (low >= past || start === undefined || stop === undefined) {
      this.#runs.splice(low, 0, [first, length]);
      return;
    }
    const from = Math.min(first, start[0]);
    this.#runs.splice(low, past - low, [from, Math.max(end, stop[0] + stop[1]) - from]);
  }

  /** The nodes `first..first + length` taken out. */
  cut(first: number, length: number): void {
    const end = first + length;
    let low = 0;
    let high = this.#runs.length;
    while (low < high) {
      const middle = (low + high) >>> 1;
      const run = this.#runs[middle];
      if (run !== undefined && run[0] + run[1] <= first) low = middle + 1;
      else high = middle;
    }
    const past = this.#past(end - 1);
    const [start, stop] = [this.#runs[low], this.#runs[past - 1]];
    if (low >= past || start === undefined || stop === undefined) return;
    const pieces: [number, number][] = [];
    if (start[0] < first) pieces.push([start[0], first - start[0]]);
    if (stop[0] + stop[1] > end) pieces.push([end, stop[0] + stop[1] - end]);
    this.#runs.splice(low, past - low, ...pieces);
  }

  /** The runs that end past `node`, ascending. */
  *after(node: number): Generator<readonly [number, number]> {
    let [low, high] = [0, this.#runs.length];
    while (low < high) {
      const middle = (low + high) >>> 1;
      const run = this.#runs[middle];
      if (run !== undefined && run[0] + run[1] <= node) low = middle + 1;
      else high = middle;
    }
    for (let at = low; at < this.#runs.length; at++) {
      const run = this.#runs[at];
      if (run !== undefined) yield run;
    }
  }

  remove(node: number): void {
    const at = this.#at(node);
    const run = at === undefined ? undefined : this.#runs[at];
    if (at === undefined || run === undefined) return;
    const [first, length] = run;
    const end = first + length;
    if (length === 1) this.#runs.splice(at, 1);
    else if (node === first) {
      run[0] = first + 1;
      run[1] = length - 1;
    } else if (node === end - 1) run[1] = length - 1;
    else {
      run[1] = node - first;
      this.#runs.splice(at + 1, 0, [node + 1, end - node - 1]);
    }
  }

  get empty(): boolean {
    return this.#runs.length === 0;
  }

  get runs(): readonly (readonly [number, number])[] {
    return this.#runs;
  }
}
