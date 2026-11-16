/**
 * A keyed container's chunk (`keyed.ts`): its entries in name order, each name against the one
 * before.
 *
 * ```text
 * slots = uv(n) (uv(shared) lp(rest) value)*
 * ```
 *
 * `crates/sequence/src/chunk/keyed.rs` is the same.
 */
import type { Value } from "convex/values";

import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import type { Inc } from "./key";

/** One entry: its name and its value. */
export interface Slot {
  readonly name: Uint8Array;
  value: Value;
}

/** A chunk of a keyed container: its entries in name order. */
export class Slots {
  constructor(
    readonly number: Inc,
    public entries: Slot[] = [],
  ) {}

  /** Names in byte order. */
  static order(this: void, left: Uint8Array, right: Uint8Array): number {
    const length = Math.min(left.length, right.length);
    for (let at = 0; at < length; at++) {
      const a = left[at] ?? 0;
      const b = right[at] ?? 0;
      if (a !== b) return a - b;
    }
    return left.length - right.length;
  }

  /** Whether `prefix` opens `name`. */
  static opens(this: void, name: Uint8Array, prefix: Uint8Array): boolean {
    return name.length >= prefix.length && prefix.every((byte, at) => name[at] === byte);
  }

  /** Whether two values spell the same bytes. */
  static same(this: void, left: Value, right: Value): boolean {
    return Slots.order(Slots.#spelled(left), Slots.#spelled(right)) === 0;
  }

  static #spelled(value: Value): Uint8Array {
    const out = new Bytes();
    out.value(value);
    return out.finish();
  }

  #search(name: Uint8Array): [boolean, number] {
    let [lo, hi] = [0, this.entries.length];
    while (lo < hi) {
      const mid = (lo + hi) >>> 1;
      const slot = this.entries[mid];
      if (slot === undefined) break;
      const at = Slots.order(slot.name, name);
      if (at === 0) return [true, mid];
      if (at < 0) lo = mid + 1;
      else hi = mid;
    }
    return [false, lo];
  }

  get(name: Uint8Array): Value | undefined {
    const [found, at] = this.#search(name);
    return found ? this.entries[at]?.value : undefined;
  }

  /** `name` holding `value`; answers whether the entries changed. */
  put(name: Uint8Array, value: Value): boolean {
    const [found, at] = this.#search(name);
    const slot = found ? this.entries[at] : undefined;
    if (slot !== undefined) {
      if (Slots.same(slot.value, value)) return false;
      slot.value = value;
      return true;
    }
    this.entries.splice(at, 0, { name, value });
    return true;
  }

  /** Every entry whose name `prefix` opens taken out; answers how many. */
  strip(prefix: Uint8Array): number {
    const [, from] = this.#search(prefix);
    let to = from;
    while (to < this.entries.length && Slots.opens(this.entries[to]?.name ?? prefix, prefix)) to++;
    this.entries.splice(from, to - from);
    return to - from;
  }

  /** `name` taken out; answers whether it stood. */
  take(name: Uint8Array): boolean {
    const [found, at] = this.#search(name);
    if (found) this.entries.splice(at, 1);
    return found;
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
      out.value(slot.value);
      prev = slot.name;
    }
  }

  encode(): Uint8Array {
    const out = new Bytes();
    this.write(out);
    return out.finish();
  }

  clone(): Slots {
    return new Slots(
      this.number,
      this.entries.map((slot) => ({ name: slot.name, value: slot.value })),
    );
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
      entries.push({ name, value: reader.value() });
      prev = name;
    }
    return new Slots(number, entries);
  }

  static decode(this: void, bytes: Uint8Array, number: Inc): Slots {
    const reader = new Reader(bytes);
    const slots = Slots.read(reader, number);
    reader.finish();
    return slots;
  }
}
