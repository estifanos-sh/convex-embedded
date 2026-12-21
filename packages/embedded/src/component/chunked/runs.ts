/** {@link Intervals} */
import { lis } from "../../sequence/diff";
import type { Intervals } from "../../../../../docs/spec/fields/log.yaml";

/** {@link Intervals} */
export interface Hunk {
  readonly old: readonly [number, number];
  readonly now: readonly [number, number];
}

/** {@link Intervals} */
export class Runs {
  constructor(
    readonly old: number,
    readonly now: number,
    readonly same: (at: number, to: number) => boolean,
  ) {}

  get hull(): Hunk {
    return Runs.#hull(this.old, this.now, this.same);
  }

  /** {@link Intervals} */
  changed(old: readonly (string | undefined)[], now: readonly (string | undefined)[]): Hunk[] {
    return Runs.#changed(old, now, this.same, this.hull);
  }

  static #hull(old: number, now: number, same: (at: number, to: number) => boolean): Hunk {
    let prefix = 0;
    while (prefix < old && prefix < now && same(prefix, prefix)) prefix += 1;
    let suffix = 0;
    while (suffix < Math.min(old, now) - prefix && same(old - 1 - suffix, now - 1 - suffix))
      suffix += 1;
    return { old: [prefix, old - suffix], now: [prefix, now - suffix] };
  }

  static #changed(
    old: readonly (string | undefined)[],
    now: readonly (string | undefined)[],
    same: (at: number, to: number) => boolean,
    hull: Hunk,
  ): Hunk[] {
    const [from, oldTo] = hull.old;
    const nowTo = hull.now[1];
    if (from === oldTo && from === nowTo) return [];
    const keyed = new Map<string, { old: number[]; now: number[] }>();
    for (const [side, keys, to] of [
      ["old", old, oldTo],
      ["now", now, nowTo],
    ] as const)
      for (let at = from; at < to; at += 1) {
        const key = keys[at];
        if (key === undefined) continue;
        const held = keyed.get(key) ?? { old: [], now: [] };
        held[side].push(at);
        keyed.set(key, held);
      }
    const pairs: [number, number][] = [];
    for (let at = from; at < nowTo; at += 1) {
      const key = now[at];
      const held = key === undefined ? undefined : keyed.get(key);
      const was = held?.old[0];
      if (held?.old.length === 1 && held.now.length === 1 && was !== undefined && same(was, at))
        pairs.push([was, at]);
    }
    const anchors = lis(pairs.map(([was]) => was)).flatMap((index) => {
      const pair = pairs[index];
      return pair === undefined ? [] : [pair];
    });
    const runs: Hunk[] = [];
    let was = from;
    let is = from;
    for (const [anchorOld, anchorNow] of [...anchors, [oldTo, nowTo] as const]) {
      const run = Runs.#hull(anchorOld - was, anchorNow - is, (at, to) => same(was + at, is + to));
      if (run.old[0] < run.old[1] || run.now[0] < run.now[1])
        runs.push({
          old: [was + run.old[0], was + run.old[1]],
          now: [is + run.now[0], is + run.now[1]],
        });
      was = anchorOld + 1;
      is = anchorNow + 1;
    }
    const reach = runs.map((_, index) => index);
    for (const held of keyed.values()) {
      if (held.old.length + held.now.length < 2) continue;
      const inside = new Set<number>();
      const touched = new Set<number>();
      for (const side of ["old", "now"] as const)
        for (const at of held[side]) {
          const run = Runs.#after(runs, side, at);
          if (run < runs.length && (runs[run]?.[side][0] ?? 0) <= at) {
            inside.add(run);
            touched.add(run);
          } else if (run > 0 && run < runs.length) touched.add(run - 1).add(run);
        }
      if (inside.size === 0 || touched.size < 2) continue;
      const low = Math.min(...touched);
      const high = Math.max(...touched);
      for (let run = low; run <= high; run += 1) reach[run] = Math.max(reach[run] ?? run, high);
    }
    const out: Hunk[] = [];
    for (let run = 0; run < runs.length;) {
      let high = reach[run] ?? run;
      for (let next = run; next <= high; next += 1) high = Math.max(high, reach[next] ?? next);
      const first = runs[run];
      const last = runs[high];
      if (first !== undefined && last !== undefined)
        out.push({ old: [first.old[0], last.old[1]], now: [first.now[0], last.now[1]] });
      run = high + 1;
    }
    return out;
  }

  static #after(runs: readonly Hunk[], side: "old" | "now", at: number): number {
    let low = 0;
    let high = runs.length;
    while (low < high) {
      const middle = (low + high) >> 1;
      if ((runs[middle]?.[side][1] ?? 0) <= at) low = middle + 1;
      else high = middle;
    }
    return low;
  }
}
