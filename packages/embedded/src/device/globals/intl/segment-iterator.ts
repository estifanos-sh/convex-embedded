import { Builtins } from "./builtins";
import { type SegmentData, Segments } from "./segments";

/** What `SegmentIterator` is made with, which no application can construct. */
class Made {
  constructor(readonly segments: Segments) {}
}

/** `%SegmentIteratorPrototype%` (V8's `JSSegmentIterator`): the segments of a `Segments`, in order. */
export class SegmentIterator {
  readonly #segments: Segments;
  #at = 0;

  constructor(made: unknown) {
    if (!(made instanceof Made)) throw new TypeError("Illegal constructor");
    this.#segments = made.segments;
  }

  static made(segments: Segments): SegmentIterator {
    return new SegmentIterator(new Made(segments));
  }

  next(): IteratorResult<SegmentData, undefined> {
    if (typeof this !== "object" || this === null || !(#segments in this)) {
      throw Builtins.incompatible("%SegmentIterator.prototype%.next", this);
    }
    if (this.#at >= Segments.count(this.#segments)) return { value: undefined, done: true };
    const value = Segments.data(this.#segments, this.#at);
    this.#at += 1;
    return { value, done: false };
  }
}
