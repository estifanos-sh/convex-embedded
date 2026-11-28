/**
 * A keyed container's chunk (`keyed.ts`): its entries in name order, each name against the one
 * before.
 *
 * ```text
 * slots = uv(n) (uv(shared) lp(rest) uv(tag) value? (rank | principal)?)* uv(m) (principal uv(stamp))*
 *         -- tag 1 a value, 2 a floor, 4 a strip's, 8 a collected floor, its principal alone
 * ```
 *
 * `crates/sequence/src/chunk/keyed.rs` is the same.
 */
import type { Value } from "convex/values";

import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import type { Inc } from "./key";
import { PRINCIPAL, Rank } from "./rank";
import type { Framed, Front as Rule } from "../../../../../docs/spec/fields/conflicts.yaml";

/** A principal's front: every op of it still to come is stamped past `stamp` ({@link Rule}). */
export interface Front {
  readonly principal: Uint8Array;
  readonly stamp: number;
}

/** One entry: its name, its value, none once a framed reset cleared it, and the floor the last
 * framed reset at it left ({@link Framed}). A strip's floor covers every name under the entry's
 * too. */
export interface Slot {
  readonly name: Uint8Array;
  value: Value | undefined;
  floor?: Rank;
  strip?: boolean;
}

const VALUED = 1;
const FLOORED = 2;
const STRIPPED = 4;
const COLLECTED = 8;

/** A chunk of a keyed container: its entries in name order, and each principal's mark, the
 * greatest front its floors here were collected at ({@link Rule}). */
export class Slots {
  constructor(
    readonly number: Inc,
    public entries: Slot[] = [],
    public marks: Front[] = [],
  ) {}

  /** `principal`'s mark here, 0 for none: a framed op of it stamped at or below it is refused
   * ({@link Rule}). */
  mark(principal: Uint8Array): number {
    return this.marks.find((mark) => Slots.order(mark.principal, principal) === 0)?.stamp ?? 0;
  }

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

  /** The least name above `low` that `high`, the least name above it, opens: its shortest prefix
   * past where the two part, which names a split's upper chunk, so a directory holds no entry's
   * name whole. */
  static least(this: void, low: Uint8Array, high: Uint8Array): Uint8Array {
    let shared = 0;
    while (shared < low.length && shared < high.length && low[shared] === high[shared]) shared += 1;
    return high.slice(0, shared + 1);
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

  /** The value `name` holds, none where it holds none or a reset cleared it. */
  get(name: Uint8Array): Value | undefined {
    return this.slot(name)?.value;
  }

  slot(name: Uint8Array): Slot | undefined {
    const [found, at] = this.#search(name);
    return found ? this.entries[at] : undefined;
  }

  /** The entries that hold a value, in name order. */
  get live(): Slot[] {
    return this.entries.filter((slot) => slot.value !== undefined);
  }

  /** `name` holding `value`, written at `rank`: a framed reset's, none for any other write.
   * Answers whether the entry changed. */
  put(name: Uint8Array, value: Value, rank?: Rank): boolean {
    const [found, at] = this.#search(name);
    const slot = found ? this.entries[at] : undefined;
    if (slot !== undefined) {
      const [floor, strip] = Slots.#floored(slot, rank, false);
      const same =
        Slots.#floors(slot.floor, floor) &&
        (slot.strip === true) === strip &&
        slot.value !== undefined &&
        Slots.same(slot.value, value);
      slot.value = value;
      Slots.#floor(slot, floor, strip);
      return !same;
    }
    const added: Slot = { name, value };
    Slots.#floor(added, rank, false);
    this.entries.splice(at, 0, added);
    return true;
  }

  /** A declared map's or set's head at `name` where it holds no value, its floor as it stood. */
  reach(name: Uint8Array, head: Value): boolean {
    const [found, at] = this.#search(name);
    const slot = found ? this.entries[at] : undefined;
    if (slot === undefined) {
      this.entries.splice(at, 0, { name, value: head });
      return true;
    }
    if (slot.value !== undefined) return false;
    slot.value = head;
    return true;
  }

  /** A count's sum at `name` moved to `sum`, its floor as it stood: a sum is no reset. */
  sum(name: Uint8Array, sum: bigint): boolean {
    const [found, at] = this.#search(name);
    const slot = found ? this.entries[at] : undefined;
    if (slot === undefined) {
      this.entries.splice(at, 0, { name, value: sum });
      return true;
    }
    const same = slot.value === sum;
    slot.value = sum;
    return !same;
  }

  /** {@link Rule}: every floor stamped at or below its principal's front in `fronts`, an entry's
   * or a strip's, collected to its principal at the least rank (`lean/Embedded/Front.lean`,
   * `retire_fold`), the principal's mark raised to the front where one was. Answers how many
   * entries changed. */
  collect(fronts: readonly Front[]): number {
    let changed = 0;
    for (const front of fronts) {
      const held = Rank.held(front.principal);
      let collected = 0;
      for (const slot of this.entries) {
        const floor = slot.floor;
        if (
          floor === undefined ||
          !floor.of(front.principal) ||
          floor.stamp > front.stamp ||
          floor.equals(held)
        )
          continue;
        slot.floor = held;
        collected += 1;
      }
      if (collected === 0) continue;
      changed += collected;
      const at = this.marks.findIndex((mark) => Slots.order(mark.principal, front.principal) === 0);
      const mark = Math.max(this.marks[at]?.stamp ?? 0, front.stamp);
      if (at < 0) this.marks.push({ principal: front.principal, stamp: mark });
      else this.marks[at] = { principal: front.principal, stamp: mark };
    }
    this.marks.sort((a, b) => Slots.order(a.principal, b.principal));
    return changed;
  }

  /** `name` taken out, written at `rank`: kept cleared where a floor stands after it, removed
   * where none does. Answers whether the entry changed. */
  take(name: Uint8Array, rank?: Rank): boolean {
    const [found, at] = this.#search(name);
    const slot = found ? this.entries[at] : undefined;
    if (slot === undefined) return rank !== undefined && this.marked(name, rank, false);
    const [floor, strip] = Slots.#floored(slot, rank, false);
    if (floor === undefined) {
      this.entries.splice(at, 1);
      return true;
    }
    const same =
      slot.value === undefined && floor.equals(slot.floor) && (slot.strip === true) === strip;
    slot.value = undefined;
    Slots.#floor(slot, floor, strip);
    return !same;
  }

  /** Every entry whose name `prefix` opens taken out, but one a later framed reset of the same
   * principal left, at it or at a strip's name between `prefix` and it, which stands where it is:
   * in session order it was written after the strip. An entry under a floor the strip does not
   * move is kept cleared under it. `above` holds the names of the strips under `prefix` that
   * outrank `rank`, carried from the chunks before in name order. Answers how many entries
   * changed and how many stood. */
  strip(prefix: Uint8Array, rank: Rank | undefined, above: Uint8Array[]): [number, number] {
    const [, from] = this.#search(prefix);
    let taken = 0;
    let stood = 0;
    let at = from;
    for (let slot = this.entries[at]; slot !== undefined; slot = this.entries[at]) {
      if (!Slots.opens(slot.name, prefix)) break;
      for (
        let mark = above.at(-1);
        mark !== undefined && !Slots.opens(slot.name, mark);
        mark = above.at(-1)
      )
        above.pop();
      const outranks =
        Slots.order(slot.name, prefix) !== 0 && rank !== undefined && !rank.admits(slot.floor);
      if (outranks && slot.strip === true) above.push(slot.name);
      const outranked = outranks || above.length > 0;
      const floor = slot.floor;
      const floored = floor !== undefined && (rank === undefined || !rank.moves(floor));
      if (outranked) {
        stood += 1;
        at += 1;
      } else if (floored) {
        if (slot.value !== undefined) taken += 1;
        slot.value = undefined;
        at += 1;
      } else {
        this.entries.splice(at, 1);
        taken += 1;
      }
    }
    return [taken, stood];
  }

  /** `name` marked by a framed reset of `rank`, a strip's covering the names under it: cleared,
   * or holding `head`, the head it keeps for the entries a strip left under it. */
  marked(name: Uint8Array, rank: Rank, marking: boolean, head?: Value): boolean {
    const [found, at] = this.#search(name);
    const slot = found ? this.entries[at] : undefined;
    if (slot === undefined) {
      const added: Slot = { name, value: head };
      Slots.#floor(added, rank, marking);
      this.entries.splice(at, 0, added);
      return true;
    }
    const [floor, strip] = Slots.#floored(slot, rank, marking);
    const same =
      Slots.#floors(slot.floor, floor) &&
      (slot.strip === true) === strip &&
      (slot.value === undefined
        ? head === undefined
        : head !== undefined && Slots.same(slot.value, head));
    slot.value = head;
    Slots.#floor(slot, floor, strip);
    return !same;
  }

  /** The floor and strip mark `held` keeps after a write of `rank` ({@link Framed}). */
  static #floored(
    this: void,
    held: Slot,
    rank: Rank | undefined,
    strip: boolean,
  ): [Rank | undefined, boolean] {
    return rank !== undefined && rank.moves(held.floor)
      ? [rank, strip]
      : [held.floor, held.strip === true];
  }

  static #floor(this: void, slot: Slot, floor: Rank | undefined, strip: boolean): void {
    if (floor === undefined) delete slot.floor;
    else slot.floor = floor;
    if (strip) slot.strip = true;
    else delete slot.strip;
  }

  static #floors(this: void, left: Rank | undefined, right: Rank | undefined): boolean {
    return left === undefined ? right === undefined : left.equals(right);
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
      const held = floor?.equals(Rank.held(floor.principal)) === true;
      const tag =
        (slot.value === undefined ? 0 : VALUED) |
        (floor === undefined ? 0 : FLOORED) |
        (slot.strip === true ? STRIPPED : 0) |
        (held ? COLLECTED : 0);
      out.u32(tag);
      if (slot.value !== undefined) out.value(slot.value);
      if (held) out.raw(floor.principal);
      else floor?.write(out);
      prev = slot.name;
    }
    out.count(this.marks.length);
    for (const mark of this.marks) {
      out.raw(mark.principal);
      out.count(mark.stamp);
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
      this.entries.map((slot) => ({ ...slot })),
      [...this.marks],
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
      const tag = reader.u32();
      if (
        tag > (VALUED | FLOORED | STRIPPED | COLLECTED) ||
        (tag & (VALUED | FLOORED)) === 0 ||
        ((tag & (STRIPPED | COLLECTED)) !== 0 && (tag & FLOORED) === 0)
      )
        reader.refuse("an entry holding a value or a floor");
      const slot: Slot = { name, value: (tag & VALUED) === 0 ? undefined : reader.value() };
      if ((tag & COLLECTED) !== 0) slot.floor = Rank.held(reader.take(PRINCIPAL).slice());
      else if ((tag & FLOORED) !== 0) slot.floor = Rank.read(reader);
      if ((tag & STRIPPED) !== 0) slot.strip = true;
      entries.push(slot);
      prev = name;
    }
    const m = reader.count();
    const marks: Front[] = [];
    for (let at = 0; at < m; at++) {
      const principal = reader.take(PRINCIPAL).slice();
      const stamp = reader.u64();
      if (stamp > Number.MAX_SAFE_INTEGER) reader.refuse("an integer within 2^53 - 1");
      const last = marks[marks.length - 1];
      if (last !== undefined && Slots.order(last.principal, principal) >= 0)
        reader.refuse("marks in principal order");
      marks.push({ principal, stamp: Number(stamp) });
    }
    return new Slots(number, entries, marks);
  }

  static decode(this: void, bytes: Uint8Array, number: Inc): Slots {
    const reader = new Reader(bytes);
    const slots = Slots.read(reader, number);
    reader.finish();
    return slots;
  }
}
