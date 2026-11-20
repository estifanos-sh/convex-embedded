import { NONE } from "./rows";

interface Reached {
  readonly paths: readonly string[];
  rows: number;
}

/**
 * The texts and lists each row reached, by their slots in order. A row names one of the distinct
 * slot sets, so the rows of one text share a single set; a set no row names is freed.
 */
export class Reach {
  readonly #of: number[] = [];
  readonly #sets: (Reached | undefined)[] = [];
  readonly #index = new Map<string, number>();
  readonly #free: number[] = [];

  get(row: number): readonly string[] {
    const set = this.#of[row];
    return set === undefined || set === NONE ? [] : (this.#sets[set]?.paths ?? []);
  }

  add(row: number, key: string): void {
    const held = this.get(row);
    let [low, high] = [0, held.length];
    while (low < high) {
      const middle = (low + high) >>> 1;
      if ((held[middle] ?? "") < key) low = middle + 1;
      else high = middle;
    }
    if (held[low] === key) return;
    this.#name(row, this.#intern([...held.slice(0, low), key, ...held.slice(low)]));
  }

  take(row: number): readonly string[] {
    const paths = this.get(row);
    this.#name(row, NONE);
    return paths;
  }

  retain(keep: (row: number) => boolean): void {
    for (const [row, set] of this.#of.entries())
      if (set !== NONE && !keep(row)) this.#name(row, NONE);
  }

  #intern(paths: readonly string[]): number {
    const key = JSON.stringify(paths);
    const found = this.#index.get(key);
    if (found !== undefined) return found;
    const set = this.#free.pop() ?? this.#sets.length;
    this.#sets[set] = { paths, rows: 0 };
    this.#index.set(key, set);
    return set;
  }

  #name(row: number, set: number): void {
    if (row >= this.#of.length) {
      if (set === NONE) return;
      while (this.#of.length <= row) this.#of.push(NONE);
    }
    const was = this.#of[row] ?? NONE;
    if (was === set) return;
    this.#of[row] = set;
    const named = this.#sets[set];
    if (named !== undefined) named.rows += 1;
    const left = this.#sets[was];
    if (left === undefined) return;
    left.rows -= 1;
    if (left.rows > 0) return;
    this.#index.delete(JSON.stringify(left.paths));
    this.#sets[was] = undefined;
    this.#free.push(was);
  }
}
