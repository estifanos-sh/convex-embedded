import type { Value } from "convex/values";

import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import type { Inc } from "./key";
import { Rank } from "./rank";
import type { Framed } from "../../../../../docs/spec/fields/conflicts.yaml";

/** {@link Framed} */
export interface Slot {
  readonly name: Uint8Array;
  value: Value | undefined;
  floor?: Rank;
  strip?: boolean;
}

const VALUED = 1;
const FLOORED = 2;
const STRIPPED = 4;

export class Slots {
  constructor(
    readonly number: Inc,
    public entries: Slot[] = [],
  ) {}

  static order(this: void, left: Uint8Array, right: Uint8Array): number {
    const length = Math.min(left.length, right.length);
    for (let at = 0; at < length; at++) {
      const a = left[at] ?? 0;
      const b = right[at] ?? 0;
      if (a !== b) return a - b;
    }
    return left.length - right.length;
  }

  static opens(this: void, name: Uint8Array, prefix: Uint8Array): boolean {
    return name.length >= prefix.length && prefix.every((byte, at) => name[at] === byte);
  }

  get live(): Slot[] {
    return this.entries.filter((slot) => slot.value !== undefined);
  }

  write(out: Bytes): void {
    out.count(this.entries.length);
    let prev: Uint8Array = new Uint8Array();
    for (const slot of this.entries) {
      let shared = 0;
      while (
        shared < prev.length &&
        shared < slot.name.length &&
        prev[shared] === slot.name[shared]
      )
        shared++;
      out.u32(shared);
      out.bytes(slot.name.subarray(shared));
      const floor = slot.floor;
      const tag =
        (slot.value === undefined ? 0 : VALUED) |
        (floor === undefined ? 0 : FLOORED) |
        (slot.strip === true ? STRIPPED : 0);
      out.u32(tag);
      if (slot.value !== undefined) out.value(slot.value);
      floor?.write(out);
      prev = slot.name;
    }
  }

  encode(): Uint8Array {
    const out = new Bytes();
    this.write(out);
    return out.finish();
  }

  static read(this: void, reader: Reader, number: Inc): Slots {
    const n = reader.count();
    const entries: Slot[] = [];
    let prev: Uint8Array | undefined;
    for (let at = 0; at < n; at++) {
      const shared = reader.u32();
      const rest = reader.bytes();
      const before = prev ?? new Uint8Array();
      if (shared > before.length) reader.refuse("a name sharing no more than the one before");
      const name = new Uint8Array(shared + rest.length);
      name.set(before.subarray(0, shared));
      name.set(rest, shared);
      if (prev !== undefined && Slots.order(name, prev) <= 0) reader.refuse("names in order");
      const tag = reader.u32();
      if (
        tag > (VALUED | FLOORED | STRIPPED) ||
        (tag & (VALUED | FLOORED)) === 0 ||
        ((tag & STRIPPED) !== 0 && (tag & FLOORED) === 0)
      )
        reader.refuse("an entry holding a value or a floor");
      const slot: Slot = { name, value: (tag & VALUED) === 0 ? undefined : reader.value() };
      if ((tag & FLOORED) !== 0) slot.floor = Rank.read(reader);
      if ((tag & STRIPPED) !== 0) slot.strip = true;
      entries.push(slot);
      prev = name;
    }
    return new Slots(number, entries);
  }

  static decode(this: void, bytes: Uint8Array, number: Inc): Slots {
    return Reader.whole(bytes, (reader) => Slots.read(reader, number));
  }
}
