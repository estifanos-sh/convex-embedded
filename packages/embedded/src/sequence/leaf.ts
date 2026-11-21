/**
 * A set member as the write law reads a held set ({@link Keyed}): its index key, which orders it
 * in Convex's value order, and its value's encoding beside it.
 * `crates/sequence/src/leaf.rs` is the same.
 */
import type { Value } from "convex/values";

import { Reader } from "../lib/reader";
import { Key } from "./key";
import { Values } from "./values";
import type { Keyed } from "../../../../docs/spec/fields/conflicts.yaml";

/** A held member: its key and the encoding of the value it holds. */
export interface Leaf {
  readonly key: Uint8Array;
  readonly data: Uint8Array;
}

export class Member implements Leaf {
  private constructor(
    readonly key: Uint8Array,
    readonly data: Uint8Array,
  ) {}

  /** The leaf `value` stands as, keyed by its index key. */
  static added(this: void, value: Value): Member {
    return new Member(Key.of(value), Values.encode(value));
  }

  /** The member a leaf holds. */
  static decode(this: void, leaf: Leaf): Value {
    const reader = new Reader(leaf.data);
    const value = reader.value();
    reader.finish();
    return value;
  }
}
