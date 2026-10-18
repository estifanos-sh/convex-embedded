import { Builtins } from "./builtins";
import { NumberFormat } from "./number";

/** A segment as `Segments` answers it. */
export interface SegmentData {
  segment: string;
  index: number;
  input: string;
  isWordLike?: boolean;
}

/** What `Segments` is made with, which no application can construct. */
class Made {
  constructor(
    readonly text: string,
    readonly flat: number[],
    readonly words: boolean,
  ) {}
}

/**
 * A string's segments (V8's `JSSegments`, `src/objects/js-segments.cc`): `containing` and the
 * iterator over the boundaries `__native.intl.segments` found, flat as
 * `[start, wordLike, …, length]`.
 */
export class Segments {
  readonly #text: string;
  readonly #flat: number[];
  readonly #words: boolean;

  constructor(made: unknown) {
    if (!(made instanceof Made)) throw new TypeError("Illegal constructor");
    this.#text = made.text;
    this.#flat = made.flat;
    this.#words = made.words;
  }

  static made(text: string, flat: number[], words: boolean): Segments {
    return new Segments(new Made(text, flat, words));
  }

  /** `value` when it is a segments object, else V8's `TypeError` for `method`. */
  static receive(value: unknown, method: string): Segments {
    if (typeof value === "object" && value !== null && #flat in value) return value;
    throw Builtins.incompatible(method, value);
  }

  /** The count of segments. */
  static count(self: Segments): number {
    return (self.#flat.length - 1) / 2;
  }

  /** The segment at a position in the order of segments (V8's `CreateSegmentDataObject`). */
  static data(self: Segments, at: number): SegmentData {
    const start = self.#flat[at * 2] ?? 0;
    const end = self.#flat[at * 2 + 2] ?? self.#text.length;
    const out: SegmentData = {
      segment: self.#text.slice(start, end),
      index: start,
      input: self.#text,
    };
    if (self.#words) out.isWordLike = self.#flat[at * 2 + 1] === 1;
    return out;
  }

  containing(index?: unknown): SegmentData | undefined {
    const self = Segments.receive(this, "%Segments.prototype%.containing");
    const number = NumberFormat.number(index);
    const n = Number.isNaN(number) ? 0 : Math.trunc(number);
    const text = self.#text;
    if (n < 0 || n >= text.length) return undefined;
    let low = 0;
    let high = Segments.count(self) - 1;
    while (low < high) {
      const middle = (low + high + 1) >> 1;
      if ((self.#flat[middle * 2] ?? 0) <= n) low = middle;
      else high = middle - 1;
    }
    return Segments.data(self, low);
  }
}
