/**
 * A chunk's mark section (wmarkspike.md, build3.md §9): positional stretches over its chars, each
 * naming an entry of a table of mark keys and values.
 *
 * ```text
 * marks   = uv(0)                                   -- unmarked: 1 B
 *         | uv(entries) (lp(key) value)* uv(stretches) (u32(gap) u32(len) uv(entry))*
 * ```
 *
 * The spelling is canonical whatever order or splitting the stretches stand in: adjacent
 * stretches of one key and value are one, stretches sort by start then entry, and the table
 * holds its entries in first appearance in char order, a start's entries by their mark key's
 * bytes. `crates/sequence/src/chunk/marks.rs` is the same.
 */
import type { Value } from "convex/values";

import { Hex } from "../../lib/digest";
import { EmbeddedInvariantError } from "../../lib/error";
import type { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import { Scalars } from "./text";

/** Chars `start` to `start + len` of a chunk hold `value` under mark `key`. */
export interface Stretch {
  readonly start: number;
  readonly len: number;
  readonly key: string;
  readonly value: Value;
}

const spelled = (value: Value): Uint8Array => {
  const out = new Bytes();
  out.value(value);
  return out.finish();
};

const bytes = (a: Uint8Array, b: Uint8Array): number => {
  for (let at = 0; at < Math.min(a.length, b.length); at++) {
    const x = a[at] ?? 0;
    const y = b[at] ?? 0;
    if (x !== y) return x - y;
  }
  return a.length - b.length;
};

const sign = (a: number, b: number): number => (a < b ? -1 : a > b ? 1 : 0);

interface Spelled {
  start: number;
  len: number;
  readonly key: string;
  readonly value: Value;
  readonly spelled: Uint8Array;
}

export class Marks {
  constructor(readonly stretches: readonly Stretch[]) {}

  /** The section of a chunk of `chars` chars, in the canonical spelling. */
  write(out: Bytes, chars: number): void {
    const sorted: Spelled[] = this.stretches
      .filter((stretch) => stretch.len > 0)
      .map((stretch) => ({ ...stretch, spelled: spelled(stretch.value) }));
    if (sorted.length === 0) {
      out.count(0);
      return;
    }
    sorted.sort(
      (a, b) =>
        Scalars.compare(a.key, b.key) || sign(a.start, b.start) || bytes(a.spelled, b.spelled),
    );
    const merged: Spelled[] = [];
    for (const stretch of sorted) {
      if (stretch.start + stretch.len > chars)
        throw new EmbeddedInvariantError("sequence: a mark past its chunk's chars");
      const last = merged[merged.length - 1];
      if (last !== undefined && last.key === stretch.key) {
        if (stretch.start < last.start + last.len)
          throw new EmbeddedInvariantError("sequence: two stretches of one mark key overlap");
        if (stretch.start === last.start + last.len && bytes(last.spelled, stretch.spelled) === 0) {
          last.len += stretch.len;
          continue;
        }
      }
      merged.push({ ...stretch });
    }
    merged.sort((a, b) => sign(a.start, b.start) || Scalars.compare(a.key, b.key));
    const table: Spelled[] = [];
    const slots = new Map<string, number>();
    const entries: number[] = [];
    for (const stretch of merged) {
      const name = `${stretch.key}\u0000${Hex.encode(stretch.spelled)}`;
      let slot = slots.get(name);
      if (slot === undefined) {
        slot = table.length;
        table.push(stretch);
        slots.set(name, slot);
      }
      entries.push(slot);
    }
    const order = merged.map((stretch, at) => ({ stretch, entry: entries[at] ?? 0 }));
    order.sort((a, b) => sign(a.stretch.start, b.stretch.start) || a.entry - b.entry);
    out.count(table.length);
    for (const entry of table) {
      out.str(entry.key);
      out.raw(entry.spelled);
    }
    out.count(order.length);
    let start = 0;
    for (const { stretch, entry } of order) {
      out.u32(stretch.start - start);
      out.u32(stretch.len);
      out.count(entry);
      start = stretch.start;
    }
  }

  static read(this: void, reader: Reader, chars: number): Marks {
    const n = reader.count();
    if (n === 0) return new Marks([]);
    const table: { key: string; value: Value }[] = [];
    for (let at = 0; at < n; at++) {
      const key = reader.str();
      table.push({ key, value: reader.value() });
    }
    const count = reader.count();
    const stretches: Stretch[] = [];
    let start = 0;
    for (let at = 0; at < count; at++) {
      start += reader.u32();
      const len = reader.u32();
      const entry = table[reader.count()] ?? reader.refuse("a mark entry the section names");
      if (len === 0 || start + len > chars) reader.refuse("a stretch within its chunk");
      stretches.push({ start, len, key: entry.key, value: entry.value });
    }
    return new Marks(stretches);
  }
}
