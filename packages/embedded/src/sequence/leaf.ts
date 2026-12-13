/** {@link Keyed} */
import type { Value } from "convex/values";

import { Reader } from "../lib/reader";
import { encodeKey } from "./key";
import { Values } from "./values";
import type { Keyed } from "../../../../docs/spec/fields/conflicts.yaml";

export interface Leaf {
  readonly key: Uint8Array;
  readonly data: Uint8Array;
}

export class Member implements Leaf {
  private constructor(
    readonly key: Uint8Array,
    readonly data: Uint8Array,
  ) {}

  static added(this: void, value: Value): Member {
    return new Member(encodeKey(value), Values.encode(value));
  }

  static decode(this: void, leaf: Leaf): Value {
    const reader = new Reader(leaf.data);
    const value = reader.value();
    reader.finish();
    return value;
  }
}
