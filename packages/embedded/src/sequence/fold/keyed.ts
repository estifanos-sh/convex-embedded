import type { Value } from "convex/values";

import type { Reader } from "../../lib/reader";
import type { Writer as Bytes } from "../../lib/writer";
import { Key } from "../key";
import { Values } from "../values";
import { FLOOR, NONE, type Rows, type Seen } from "./rows";
import type { Work } from "./work";
import type { Exact, Keyed } from "../../../../../docs/spec/fields/conflicts.yaml";
import type { Purged, Seed } from "../../../../../docs/spec/fields/merge.yaml";

export interface Entry {
  readonly row: number;
  readonly index: number;
  readonly value: Value | undefined;
}

export type Covered = (row: number) => boolean;

const point = <T>(entries: readonly T[], before: (entry: T) => boolean): number => {
  let [low, high] = [0, entries.length];
  while (low < high) {
    const middle = (low + high) >>> 1;
    const entry = entries[middle];
    if (entry !== undefined && before(entry)) low = middle + 1;
    else high = middle;
  }
  return low;
};

/** {@link Keyed} */
export class Register {
  entries: Entry[] = [];

  static seeded(value: Value | undefined): Register {
    const out = new Register();
    out.entries.push({ row: FLOOR, index: 0, value });
    return out;
  }

  static at(row: number, index: number, value: Value | undefined): Register {
    const out = new Register();
    out.entries.push({ row, index, value });
    return out;
  }

  get top(): Entry | undefined {
    return this.entries.at(-1);
  }

  get winner(): Value | undefined {
    return this.entries.at(-1)?.value;
  }

  /** {@link Seed} */
  encode(out: Bytes): void {
    const last = this.entries.at(-1);
    if (last === undefined) out.byte(0);
    else if (last.value === undefined) out.byte(1);
    else {
      out.byte(2);
      out.value(last.value);
    }
  }

  static decode(reader: Reader): Register {
    const tag = reader.tag(3);
    if (tag === 0) return new Register();
    return Register.seeded(tag === 1 ? undefined : reader.value());
  }

  push(rows: Rows, row: number, index: number, value: Value | undefined): void {
    const at = point(this.entries, (entry) => rows.order(entry.row, entry.index, row, index) < 0);
    if (this.entries.length === 0) this.entries = [{ row, index, value }];
    else this.entries.splice(at, 0, { row, index, value });
  }

  #span(rows: Rows, row: number): readonly [number, number] {
    return [
      point(this.entries, (entry) => rows.order(entry.row, entry.index, row, 0) < 0),
      point(this.entries, (entry) => rows.order(entry.row, entry.index, row, NONE) <= 0),
    ];
  }

  holds(rows: Rows, row: number, index: number): boolean {
    const [low, high] = this.#span(rows, row);
    for (let at = low; at < high; at++) if (this.entries[at]?.index === index) return true;
    return false;
  }

  drop(rows: Rows, row: number, index: number): void {
    const [low, high] = this.#span(rows, row);
    for (let at = low; at < high; at++)
      if (this.entries[at]?.index === index) {
        this.entries.splice(at, 1);
        return;
      }
  }

  take(rows: Rows, row: number): Entry[] {
    const [low, high] = this.#span(rows, row);
    return this.entries.splice(low, high - low);
  }

  put(rows: Rows, taken: readonly Entry[]): void {
    for (const entry of taken) this.push(rows, entry.row, entry.index, entry.value);
  }

  get empty(): boolean {
    return this.entries.length === 0;
  }

  best(rows: Rows, seen: Seen, work: Work): Entry | undefined {
    if (seen.whole) return this.entries.at(-1);
    for (let at = this.entries.length - 1; at >= 0; at--) {
      const entry = this.entries[at];
      if (entry === undefined) continue;
      if (seen.knows(rows.meta(entry.row))) return entry;
      work.corrected += 1;
    }
    return undefined;
  }

  value(rows: Rows, seen: Seen, work: Work): Value | undefined {
    return this.best(rows, seen, work)?.value;
  }

  /** {@link Purged} */
  purge(covered: Covered): void {
    let last = -1;
    for (let at = this.entries.length - 1; at >= 0 && last < 0; at--) {
      const entry = this.entries[at];
      if (entry !== undefined && covered(entry.row)) last = at;
    }
    if (last < 0) return;
    this.entries = this.entries.filter((entry, at) => at === last || !covered(entry.row));
  }
}

const reached = (registers: Iterable<Register>, rows: Rows, seen: Seen, work: Work): boolean => {
  let reached = false;
  for (const register of registers)
    reached = register.best(rows, seen, work) !== undefined || reached;
  return reached;
};

export class Mapping {
  readonly keys = new Map<string, Register>();
  collapsed = false;

  /** {@link Seed} */
  encode(out: Bytes, declared: (key: string) => boolean): void {
    const kept = this.sorted.filter(
      ([key, register]) => register.winner !== undefined || declared(key),
    );
    out.bool(kept.length === 0 && (this.collapsed || this.keys.size > 0));
    out.count(kept.length);
    for (const [key, register] of kept) {
      out.str(key);
      register.encode(out);
    }
  }

  static decode(reader: Reader): Mapping {
    const out = new Mapping();
    out.collapsed = reader.bool();
    for (let at = reader.count(); at > 0; at--) {
      const key = reader.str();
      out.keys.set(key, Register.decode(reader));
    }
    return out;
  }

  reached(rows: Rows, seen: Seen, work: Work): boolean {
    return this.collapsed || reached(this.keys.values(), rows, seen, work);
  }

  register(key: string): Register {
    const held = this.keys.get(key);
    if (held !== undefined) return held;
    const made = new Register();
    this.keys.set(key, made);
    return made;
  }

  drop(rows: Rows, key: string, row: number, index: number): void {
    const register = this.keys.get(key);
    if (register === undefined) return;
    register.drop(rows, row, index);
    if (register.empty) this.keys.delete(key);
  }

  get sorted(): readonly (readonly [string, Register])[] {
    return [...this.keys].sort(([a], [b]) => Values.compare(a, b));
  }

  plain(rows: Rows, seen: Seen, work: Work, out: { [key: string]: Value }): void {
    for (const [key, register] of this.keys) {
      const value = register.value(rows, seen, work);
      if (value !== undefined) out[key] = value;
    }
  }
}

export class Members {
  readonly keys = new Map<string, Register>();
  collapsed = false;

  encode(out: Bytes): void {
    const members = this.sorted.flatMap(([, register]) => {
      const value = register.winner;
      return value === undefined ? [] : [value];
    });
    out.bool(members.length === 0 && (this.collapsed || this.keys.size > 0));
    out.count(members.length);
    for (const value of members) out.value(value);
  }

  static decode(reader: Reader): Members {
    const out = new Members();
    out.collapsed = reader.bool();
    for (let at = reader.count(); at > 0; at--) {
      const value = reader.value();
      out.keys.set(Key.text(value), Register.seeded(value));
    }
    return out;
  }

  reached(rows: Rows, seen: Seen, work: Work): boolean {
    return this.collapsed || reached(this.keys.values(), rows, seen, work);
  }

  member(value: Value): Register {
    const key = Key.text(value);
    const held = this.keys.get(key);
    if (held !== undefined) return held;
    const made = new Register();
    this.keys.set(key, made);
    return made;
  }

  drop(rows: Rows, value: Value, row: number, index: number): void {
    const key = Key.text(value);
    const register = this.keys.get(key);
    if (register === undefined) return;
    register.drop(rows, row, index);
    if (register.empty) this.keys.delete(key);
  }

  /** The members' keys in their byte order: lowercase hex sorts as its bytes do. */
  get sorted(): readonly (readonly [string, Register])[] {
    return [...this.keys].sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0));
  }

  members(rows: Rows, seen: Seen, work: Work): Value[] {
    const out: Value[] = [];
    for (const [, register] of this.sorted) {
      const value = register.value(rows, seen, work);
      if (value !== undefined) out.push(value);
    }
    return out;
  }
}

type Diff = readonly [number, number, number];

/** {@link Exact} */
export class Count {
  entries: Diff[] = [];
  #total = 0n;
  #collapsed = false;

  encode(out: Bytes): void {
    const total = new Uint8Array(16);
    let rest = BigInt.asUintN(128, this.#total);
    for (let at = 15; at >= 0; at--) {
      total[at] = Number(rest & 0xffn);
      rest >>= 8n;
    }
    out.raw(total);
    out.bool(this.#collapsed || this.entries.length > 0);
  }

  static decode(reader: Reader): Count {
    const out = new Count();
    let total = 0n;
    for (const byte of reader.take(16)) total = (total << 8n) | BigInt(byte);
    out.#total = BigInt.asIntN(128, total);
    out.#collapsed = reader.bool();
    return out;
  }

  push(rows: Rows, row: number, index: number, diff: number): void {
    const at = point(this.entries, ([by, on]) => rows.order(by, on, row, index) < 0);
    this.entries.splice(at, 0, [row, index, diff]);
    this.#total += BigInt(diff);
  }

  #span(rows: Rows, row: number): readonly [number, number] {
    return [
      point(this.entries, ([by, on]) => rows.order(by, on, row, 0) < 0),
      point(this.entries, ([by, on]) => rows.order(by, on, row, NONE) <= 0),
    ];
  }

  drop(rows: Rows, row: number, index: number): void {
    const [low, high] = this.#span(rows, row);
    for (let at = low; at < high; at++) {
      const entry = this.entries[at];
      if (entry?.[1] === index) {
        this.entries.splice(at, 1);
        this.#total -= BigInt(entry[2]);
        return;
      }
    }
  }

  take(rows: Rows, row: number): Diff[] {
    const [low, high] = this.#span(rows, row);
    const taken = this.entries.splice(low, high - low);
    for (const [, , diff] of taken) this.#total -= BigInt(diff);
    return taken;
  }

  put(rows: Rows, taken: readonly Diff[]): void {
    for (const [row, index, diff] of taken) this.push(rows, row, index, diff);
  }

  get empty(): boolean {
    return this.entries.length === 0 && !this.#collapsed;
  }

  reached(rows: Rows, seen: Seen, work: Work): boolean {
    if (this.#collapsed) return true;
    for (const [row] of this.entries) {
      if (seen.knows(rows.meta(row))) return true;
      work.corrected += 1;
    }
    return false;
  }

  value(rows: Rows, seen: Seen, work: Work): number {
    let sum = this.#total;
    if (!seen.whole && seen.low !== NONE) {
      for (let at = this.entries.length - 1; at >= 0; at--) {
        const entry = this.entries[at];
        if (entry === undefined) continue;
        const [row, index, diff] = entry;
        if (rows.order(row, index, seen.low, 0) < 0) break;
        work.corrected += 1;
        if (!seen.knows(rows.meta(row))) sum -= BigInt(diff);
      }
    }
    return Number(sum);
  }

  /** {@link Purged} */
  purge(covered: Covered): void {
    const held = this.entries.length;
    this.entries = this.entries.filter(([row]) => !covered(row));
    if (this.entries.length !== held) this.#collapsed = true;
  }
}
