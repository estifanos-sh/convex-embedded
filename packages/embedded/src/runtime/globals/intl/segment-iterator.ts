import { Builtins } from "./builtins";
import { type SegmentData, Segments } from "./segments";
import type { Located } from "../../../../../../docs/spec/runtime/shim.yaml";

/** {@link Located} */
class Made {
  constructor(readonly segments: Segments) {}
}

/** {@link Located} */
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
