/**
 * What one key holds at a scalar of a rich text: the value it renders, none when it is retracted,
 * and the fold seq of the unsequenced record that assigned it, 0 when an entry did
 * ({@link Claimed}). `crates/sequence/src/v2/marks.rs` `Assigned` is the same.
 */
import type { Value } from "convex/values";

import { Values } from "../values";
import type { Claimed } from "../../../../../docs/spec/fields/conflicts.yaml";

export class Assigned {
  constructor(
    readonly value: Value | undefined,
    readonly claim: number,
  ) {}

  same(other: Assigned): boolean {
    if (this.claim !== other.claim) return false;
    if (this.value === undefined || other.value === undefined) return this.value === other.value;
    return Values.equal(this.value, other.value);
  }
}
