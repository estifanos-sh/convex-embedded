import type { Value } from "convex/values";

import type { Reader } from "../../lib/reader";
import type { Writer as Bytes } from "../../lib/writer";
import { FLOOR, NONE, type Rows } from "./rows";
import { type Seen } from "./seen";
import type { Work } from "./work";
import type { Keyed } from "../../../../../docs/spec/fields/conflicts.yaml";
import type { Purged, Seed } from "../../../../../docs/spec/fields/merge.yaml";

export interface Entry {
  readonly row: number;
  readonly index: number;
  readonly value: Value | undefined;
}

export type Covered = (row: number) => boolean;

export const point = <T>(entries: readonly T[], before: (entry: T) => boolean): number => {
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

export const reachedRegisters = (
  registers: Iterable<Register>,
  rows: Rows,
  seen: Seen,
  work: Work,
): boolean => {
  let reached = false;
  for (const register of registers)
    reached = register.best(rows, seen, work) !== undefined || reached;
  return reached;
};

export type Diff = readonly [number, number, number];
