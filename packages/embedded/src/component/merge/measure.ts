import { JsonSize } from "../../merge/limits";
import type { MergeScalar } from "../../merge/model";

/** An item's `"_id":"…"` entry: its key, separators, and 35 base64url characters quoted. */
const IDENTITY = 3 + 4 + 37;
/** What wraps a tree node's value: its braces, `_id`, `value` and `children` entries, separator. */
const NODE = 2 + IDENTITY + (5 + 4) + (8 + 4 + 2) + 1;

/**
 * What one container adds to its field's projection, as `fits` measures it: its live keys (a
 * map), its items (a set, sequence or tree), and the JSON bytes of its contents. What wraps a
 * nested container is its parent's: an entry or item holding one counts the most an empty one
 * renders as, an empty cell's `null`.
 */
export interface Tally {
  readonly keys: number;
  readonly items: number;
  readonly bytes: number;
}

/** JSON byte measures of what a field renders, each at least what `fits` counts for it. */
export class Measure {
  /** The JSON bytes a scalar renders to, or a bound on them; a container's wrapping alone. */
  static scalar(value: MergeScalar): number {
    switch (value.type) {
      case "null":
      case "boolean":
        return 5;
      case "string":
        return JsonSize.text(value.value);
      case "integer":
        return JsonSize.node(0n);
      case "float":
        // The longest number JSON writes (a sign, `0.00000` and 17 digits) is as long as `$float`.
        return JsonSize.node(Number.NaN);
      case "bytes":
        return JsonSize.node(new ArrayBuffer(0)) + value.base64.length;
      case "container":
        return 4;
      case "array":
        return 2 + value.items.reduce((total, item) => total + Measure.scalar(item) + 1, 0);
      case "object":
        return (
          2 +
          value.entries.reduce(
            (total, entry) => total + JsonSize.text(entry.key) + 2 + Measure.scalar(entry.value),
            0,
          )
        );
    }
  }

  /** A map entry's JSON bytes: its key, its separators and its value. */
  static entry(key: string, value: MergeScalar): number {
    return JsonSize.text(key) + 2 + Measure.scalar(value);
  }

  /** An item's JSON bytes in its array: its value and its separator. */
  static item(value: MergeScalar): number {
    return Measure.scalar(value) + 1;
  }

  /** A list element's JSON bytes: an item, and an object's identity beside its fields. */
  static element(value: MergeScalar): number {
    const object = value.type === "object" || value.type === "container";
    return Measure.item(value) + (object ? IDENTITY : 0);
  }

  /** A tree node's JSON bytes: its value as a node object holds it, without its children. */
  static node(value: MergeScalar): number {
    return Measure.scalar(value) + NODE;
  }

  /** The JSON bytes `text` adds inside its string's quotes. */
  static text(text: string): number {
    return JsonSize.text(text) - 2;
  }
}
