import type { Answered } from "../../../../docs/spec/sync/push.yaml";

/**
 * {@link Answered}: the places of the rows a run left as their digests name them, holding no
 * collaborative value, each named once, as runs in places' order: how many places to pass, then
 * how many to take, alternately, so a run that wrote its rows as its device did answers them in two
 * numbers.
 */
export class Same {
  static encode(this: void, places: readonly number[]): number[] {
    let ordered = true;
    for (let at = 1; at < places.length && ordered; at += 1)
      ordered = (places[at - 1] ?? 0) < (places[at] ?? 0);
    const sorted = ordered ? places : [...places].sort((a, b) => a - b);
    const runs: number[] = [];
    let next = 0;
    for (const place of sorted) {
      const last = runs.length - 1;
      if (place === next && last > 0) runs[last] = (runs[last] ?? 0) + 1;
      else runs.push(place - next, 1);
      next = place + 1;
    }
    return runs;
  }

  static decode(this: void, runs: readonly number[]): number[] {
    const places: number[] = [];
    let next = 0;
    for (let at = 0; at + 1 < runs.length; at += 2) {
      next += runs[at] ?? 0;
      for (const end = next + (runs[at + 1] ?? 0); next < end; next += 1) places.push(next);
    }
    return places;
  }
}
