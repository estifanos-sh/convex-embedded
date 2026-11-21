import { NONE } from "./rows";

interface Reached {
  readonly paths: readonly string[];
  readonly key: string;
  rows: number;
}

/**
 * The texts and lists each row reached, by their slots in order. A row names one of the distinct
 * slot sets, so the rows of one text share a single set; a set no row names is freed. A row's
 * first slot interns its set at once; a row gaining another is open, its set its own, until
 * `seal` interns it once: a record reaching `k` containers costs O(k log k), never a copy and key
 * of its set per op.
 */
export class Reach {
  readonly #of: number[] = [];
  readonly #sets: (Reached | undefined)[] = [];
  readonly #index = new Map<string, number>();
  readonly #free: number[] = [];
  readonly #open = new Map<number, Set<string>>();

  get(row: number): readonly string[] {
    const open = this.#open.get(row);
    return open === undefined ? this.#held(row) : [...open].sort();
  }

  add(row: number, key: string): void {
    const open = this.#open.get(row);
    if (open !== undefined) {
      open.add(key);
      return;
    }
    const held = this.#held(row);
    let [low, high] = [0, held.length];
    while (low < high) {
      const middle = (low + high) >>> 1;
      if ((held[middle] ?? "") < key) low = middle + 1;
      else high = middle;
    }
    if (held[low] === key) return;
    if (held.length === 0) this.#name(row, this.#intern([key]));
    else this.#open.set(row, new Set([...held, key]));
  }

  seal(): void {
    for (const [row, open] of this.#open) this.#name(row, this.#intern([...open].sort()));
    this.#open.clear();
  }

  take(row: number): readonly string[] {
    const paths = this.get(row);
    this.#open.delete(row);
    this.#name(row, NONE);
    return paths;
  }

  retain(keep: (row: number) => boolean): void {
    for (const row of this.#open.keys()) if (!keep(row)) this.#open.delete(row);
    for (const [row, set] of this.#of.entries())
      if (set !== NONE && !keep(row)) this.#name(row, NONE);
  }

  #held(row: number): readonly string[] {
    const set = this.#of[row];
    return set === undefined || set === NONE ? [] : (this.#sets[set]?.paths ?? []);
  }

  #intern(paths: readonly string[]): number {
    const key = JSON.stringify(paths);
    const found = this.#index.get(key);
    if (found !== undefined) return found;
    const set = this.#free.pop() ?? this.#sets.length;
    this.#sets[set] = { paths, key, rows: 0 };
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
    this.#index.delete(left.key);
    this.#sets[was] = undefined;
    this.#free.push(was);
  }
}
