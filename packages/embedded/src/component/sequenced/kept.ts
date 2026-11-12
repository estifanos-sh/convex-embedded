import { lis } from "../../sequence/diff";
import type { Spliced } from "../../../../../docs/spec/fields/log.yaml";

/** {@link Spliced}: the items a cut keeps, as their indices before and after, in order. */
export class Kept {
  readonly pairs: [number, number][] = [];
  /** The keys read, diagonals advanced and items compared, with the anchors' search at its most. */
  work = 0;

  constructor(
    private readonly a: readonly string[],
    private readonly b: readonly string[],
  ) {
    const [first, second] = [this.#sole(a), this.#sole(b)];
    const [is, js]: [number[], number[]] = [[], []];
    for (const [key, i] of first) {
      const j = second.get(key) ?? -1;
      if (i < 0 || j < 0) continue;
      is.push(i);
      js.push(j);
    }
    this.work += js.length * Math.ceil(Math.log2(js.length + 1));
    let [i0, j0] = [0, 0];
    for (const at of lis(js)) {
      const [i, j] = [is[at] ?? 0, js[at] ?? 0];
      this.#gap(i0, i, j0, j);
      this.pairs.push([i, j]);
      [i0, j0] = [i + 1, j + 1];
    }
    this.#gap(i0, a.length, j0, b.length);
  }

  /** Each key's index where it occurs once, in order of first occurrence, and -1 where it repeats. */
  #sole(keys: readonly string[]): Map<string, number> {
    const sole = new Map<string, number>();
    keys.forEach((key, at) => sole.set(key, sole.has(key) ? -1 : at));
    this.work += keys.length;
    return sole;
  }

  #gap(a0: number, a1: number, b0: number, b1: number): void {
    if (a0 === a1 || b0 === b1) return;
    this.work += a1 - a0 + b1 - b0;
    const [before, after] = [new Set<string>(), new Set<string>()];
    for (let i = a0; i < a1; i += 1) before.add(this.a[i] ?? "");
    for (let j = b0; j < b1; j += 1) after.add(this.b[j] ?? "");
    const [xs, ys]: [number[], number[]] = [[], []];
    for (let i = a0; i < a1; i += 1) if (after.has(this.a[i] ?? "")) xs.push(i);
    for (let j = b0; j < b1; j += 1) if (before.has(this.b[j] ?? "")) ys.push(j);
    const size = xs.length + ys.length + 3;
    this.#script(xs, 0, xs.length, ys, 0, ys.length, new Int32Array(size), new Int32Array(size));
  }

  #same(xs: readonly number[], x: number, ys: readonly number[], y: number): boolean {
    this.work += 1;
    return this.a[xs[x] ?? 0] === this.b[ys[y] ?? 0];
  }

  #script(
    xs: readonly number[],
    x0: number,
    x1: number,
    ys: readonly number[],
    y0: number,
    y1: number,
    ahead: Int32Array,
    behind: Int32Array,
  ): void {
    const [n, m] = [x1 - x0, y1 - y0];
    if (n === 0 || m === 0) return;
    const keep = (x: number, y: number) => this.pairs.push([xs[x] ?? 0, ys[y] ?? 0]);
    const [edits, x, y, u, v] = this.#middle(xs, x0, x1, ys, y0, y1, ahead, behind);
    if (edits > 1) {
      this.#script(xs, x0, x0 + x, ys, y0, y0 + y, ahead, behind);
      for (let at = 0; at < u - x; at += 1) keep(x0 + x + at, y0 + y + at);
      this.#script(xs, x0 + u, x1, ys, y0 + v, y1, ahead, behind);
      return;
    }
    let shared = 0;
    while (shared < n && shared < m && this.#same(xs, x0 + shared, ys, y0 + shared)) {
      keep(x0 + shared, y0 + shared);
      shared += 1;
    }
    for (let rest = Math.min(n, m) - shared; rest > 0; rest -= 1) keep(x1 - rest, y1 - rest);
  }

  /** The script's length and its middle snake, from `(x, y)` to `(u, v)` within the window. */
  #middle(
    xs: readonly number[],
    x0: number,
    x1: number,
    ys: readonly number[],
    y0: number,
    y1: number,
    ahead: Int32Array,
    behind: Int32Array,
  ): [number, number, number, number, number] {
    const [n, m] = [x1 - x0, y1 - y0];
    const delta = n - m;
    const odd = (delta & 1) === 1;
    const off = (n + m + 3) >> 1;
    const reach = (held: Int32Array, d: number, k: number): number => {
      this.work += 1;
      if (d === 0) return 0;
      const down = k < d ? (held[off + k + 1] ?? -1) : -1;
      const right = k > -d ? (held[off + k - 1] ?? -1) : -1;
      const x = down >= 0 && down - k <= m ? down : -1;
      return right >= 0 && right < n && right >= x ? right + 1 : x;
    };
    for (let d = 0; ; d += 1) {
      for (let k = -d; k <= d; k += 2) {
        const from = reach(ahead, d, k);
        let x = from;
        if (x >= 0) while (x < n && x - k < m && this.#same(xs, x0 + x, ys, y0 + x - k)) x += 1;
        ahead[off + k] = x;
        const met = behind[off + delta - k] ?? -1;
        if (odd && x >= 0 && Math.abs(delta - k) < d && met >= 0 && x + met >= n)
          return [2 * d - 1, from, from - k, x, x - k];
      }
      for (let k = -d; k <= d; k += 2) {
        const from = reach(behind, d, k);
        let x = from;
        if (x >= 0)
          while (x < n && x - k < m && this.#same(xs, x1 - 1 - x, ys, y1 - 1 - (x - k))) x += 1;
        behind[off + k] = x;
        const met = ahead[off + delta - k] ?? -1;
        if (!odd && x >= 0 && Math.abs(delta - k) <= d && met >= 0 && x + met >= n)
          return [2 * d, n - x, m - (x - k), n - from, m - (from - k)];
      }
    }
  }
}
