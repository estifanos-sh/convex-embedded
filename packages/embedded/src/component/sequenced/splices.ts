import { type Delta, scalars } from "../../sequence/text/delta";

/** A replacement in a string: `del` scalars at scalar `at` give way to `text`. */
export interface Splice {
  readonly at: number;
  readonly del: number;
  readonly text: string;
}

/**
 * Content-defined chunks a diff matches whole: a cut falls where the rolling hash of the last
 * few dozen units says, so an edit moves the cuts beside it alone, never those past it.
 */
const CHUNK_MIN = 16;
const CHUNK_MAX = 256;

/** The splices that turn one string into another, in the first's scalars, ascending. */
export class Splices {
  /** A text change's splices, each at its place in the text before it. */
  static delta(this: void, delta: Delta): Splice[] {
    const out: Splice[] = [];
    let at = 0;
    for (const step of delta.steps) {
      if (step.kind === "retain") {
        at += step.n;
        continue;
      }
      const last = out.at(-1);
      const del = step.kind === "delete" ? step.n : 0;
      const text = step.kind === "insert" ? step.text : "";
      if (last !== undefined && last.at + last.del === at)
        out[out.length - 1] = { at: last.at, del: last.del + del, text: last.text + text };
      else out.push({ at, del, text });
      at += del;
    }
    return out;
  }

  /**
   * The splices from `before` to `after`: their content-defined chunks matched where a chunk
   * appears once in each, in the longest order both keep (patience diff, O(n log n)), the chunks
   * between matches compared from both ends, and what differs there one splice trimmed to the
   * units that differ. A value written in one place costs a splice the size of the change.
   */
  static of(this: void, before: string, after: string): Splice[] {
    const old = Splices.#cuts(before);
    const now = Splices.#cuts(after);
    const chunk = (cuts: readonly number[], text: string, at: number) =>
      text.slice(cuts[at], cuts[at + 1]);
    const seen = new Map<string, { old: number; olds: number; nows: number; now: number }>();
    for (let at = 0; at + 1 < old.length; at++) {
      const key = chunk(old, before, at);
      const held = seen.get(key);
      if (held === undefined) seen.set(key, { old: at, olds: 1, nows: 0, now: -1 });
      else held.olds++;
    }
    for (let at = 0; at + 1 < now.length; at++) {
      const held = seen.get(chunk(now, after, at));
      if (held === undefined) continue;
      held.nows++;
      held.now = at;
    }
    const pairs: [number, number][] = [];
    for (let at = 0; at + 1 < now.length; at++) {
      const held = seen.get(chunk(now, after, at));
      if (held !== undefined && held.olds === 1 && held.nows === 1) pairs.push([held.old, at]);
    }
    const anchors = Splices.#increasing(pairs);
    const out: Splice[] = [];
    const counted = { unit: 0, scalar: 0 };
    let from: [number, number] = [0, 0];
    for (const [a, b] of [...anchors, [old.length - 1, now.length - 1] as [number, number]]) {
      let [oa, ob] = from;
      let [oz, oz2] = [a, b];
      while (oa < oz && ob < oz2 && chunk(old, before, oa) === chunk(now, after, ob)) {
        oa++;
        ob++;
      }
      while (oz > oa && oz2 > ob && chunk(old, before, oz - 1) === chunk(now, after, oz2 - 1)) {
        oz--;
        oz2--;
      }
      if (oa < oz || ob < oz2) {
        const splice = Splices.#trim(
          before,
          after,
          [old[oa] ?? 0, old[oz] ?? 0],
          [now[ob] ?? 0, now[oz2] ?? 0],
          counted,
        );
        if (splice !== undefined) out.push(splice);
      }
      from = [a + 1, b + 1];
    }
    return out;
  }

  /**
   * The units `before[a0, a1)` and `after[b0, b1)` hold, their common ends trimmed, as a splice
   * in `before`'s scalars; `counted` carries the scalars before the unit a prior splice reached.
   */
  static #trim(
    before: string,
    after: string,
    [a0, a1]: [number, number],
    [b0, b1]: [number, number],
    counted: { unit: number; scalar: number },
  ): Splice | undefined {
    let start = 0;
    while (a0 + start < a1 && b0 + start < b1 && before[a0 + start] === after[b0 + start]) start++;
    if (start > 0 && Splices.#high(before.charCodeAt(a0 + start - 1))) start--;
    let end = 0;
    while (
      a1 - end > a0 + start &&
      b1 - end > b0 + start &&
      before[a1 - end - 1] === after[b1 - end - 1]
    )
      end++;
    if (end > 0 && Splices.#high(before.charCodeAt(a1 - end - 1))) end--;
    const [from, to] = [a0 + start, a1 - end];
    const text = after.slice(b0 + start, b1 - end);
    if (from === to && text === "") return undefined;
    counted.scalar += scalars(before, counted.unit, from);
    const del = scalars(before, from, to);
    const at = counted.scalar;
    counted.unit = to;
    counted.scalar += del;
    return { at, del, text };
  }

  static #high(this: void, code: number): boolean {
    return code >= 0xd800 && code < 0xdc00;
  }

  /** Where `text` cuts into chunks: 0, each cut, and its length; never inside a surrogate pair. */
  static #cuts(this: void, text: string): number[] {
    const cuts = [0];
    let hash = 0;
    let start = 0;
    for (let at = 0; at < text.length; at++) {
      const code = text.charCodeAt(at);
      let gear = Math.imul(code ^ 0x2545f491, 0x9e3779b1);
      gear ^= gear >>> 15;
      hash = ((hash << 1) + gear) | 0;
      const len = at + 1 - start;
      if (len < CHUNK_MIN || Splices.#high(code)) continue;
      if (hash >>> 26 === 0 || len >= CHUNK_MAX) {
        cuts.push(at + 1);
        start = at + 1;
      }
    }
    if (cuts.at(-1) !== text.length) cuts.push(text.length);
    return cuts;
  }

  /** The longest run of `pairs` (ascending in their second) ascending in their first too. */
  static #increasing(this: void, pairs: readonly [number, number][]): [number, number][] {
    const tails: number[] = [];
    const before: number[] = [];
    pairs.forEach(([key], at) => {
      let low = 0;
      let high = tails.length;
      while (low < high) {
        const middle = (low + high) >> 1;
        if ((pairs[tails[middle] ?? 0]?.[0] ?? 0) < key) low = middle + 1;
        else high = middle;
      }
      before[at] = low > 0 ? (tails[low - 1] ?? -1) : -1;
      tails[low] = at;
    });
    const out: [number, number][] = [];
    for (let at = tails.at(-1) ?? -1; at >= 0; at = before[at] ?? -1) {
      const pair = pairs[at];
      if (pair !== undefined) out.push(pair);
    }
    return out.reverse();
  }
}
