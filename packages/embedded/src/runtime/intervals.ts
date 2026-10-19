import { Value } from "./value";

/**
 * One end of a range over index keys: a key prefix and the side of every key extending it that
 * the end stands on. A lower end that includes its prefix stands before every key extending it
 * (`side` -1), one that excludes it after them all (+1); an upper end the other way round. An end
 * never equals a key, so a key is inside a range or outside it. The empty prefix stands before
 * every key, or after them all: an unbounded end.
 */
export interface End {
  readonly key: readonly unknown[];
  readonly side: -1 | 1;
}

/** A range of index keys: `undefined` ends are unbounded. */
export interface Interval {
  readonly lower: End | undefined;
  readonly upper: End | undefined;
}

export const FIRST: End = { key: [], side: -1 };
export const LAST: End = { key: [], side: 1 };

/** The order of range ends over index keys. */
export class Intervals {
  /** Where `a` stands against `b`: ends with equal keys and sides compare equal. */
  static compare(a: End, b: End): number {
    for (const [at, part] of a.key.slice(0, b.key.length).entries()) {
      const compared = Math.sign(Value.compare(part, b.key[at]));
      if (compared !== 0) return compared;
    }
    if (a.key.length < b.key.length) return a.side;
    if (b.key.length < a.key.length) return -b.side;
    return Math.sign(a.side - b.side);
  }
}
