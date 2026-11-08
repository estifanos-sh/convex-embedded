import { LIMITS } from "../lib/limits";
import { DocumentSize } from "../lib/size";

/** The calls a list of arguments is split into: at most `arrayItems` each, and `functionArgumentBytes` with the rest of the call's arguments. */
export class Slices {
  static *of<T>(items: readonly T[], envelope: object): Generator<T[]> {
    const base = DocumentSize.value(envelope);
    let slice: T[] = [];
    let bytes = base;
    for (const item of items) {
      const size = DocumentSize.value(item);
      if (
        slice.length > 0 &&
        (slice.length === LIMITS.arrayItems || bytes + size > LIMITS.functionArgumentBytes)
      ) {
        yield slice;
        slice = [];
        bytes = base;
      }
      slice.push(item);
      bytes += size;
    }
    if (slice.length > 0) yield slice;
  }
}
