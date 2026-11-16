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

  /** `n` unmarked chars come in at char `at`; a stretch across `at` is cut around them. */
  open(at: number, n: number): Marks {
    const out: Stretch[] = [];
    for (const stretch of this.stretches) {
      const end = stretch.start + stretch.len;
      if (stretch.start >= at) out.push({ ...stretch, start: stretch.start + n });
      else if (end > at) {
        out.push({ ...stretch, len: at - stretch.start });
        out.push({ ...stretch, start: at + n, len: end - at });
      } else out.push(stretch);
    }
    return new Marks(out);
  }

  /** Chars `at` to `at + n` are gone. */
  close(at: number, n: number): Marks {
    const hi = at + n;
    const moved = (edge: number): number => (edge >= hi ? edge - n : Math.min(edge, at));
    const out: Stretch[] = [];
    for (const stretch of this.stretches) {
      const start = moved(stretch.start);
      const len = moved(stretch.start + stretch.len) - start;
      if (len > 0) out.push({ ...stretch, start, len });
    }
    return new Marks(out);
  }

  /** Chars of `ranges` (each a start and a length, in order and apart) take `value` under mark
   * `key`, or lose the key when there is none: the last paint of a char and key stands. */
  paint(
    ranges: readonly (readonly [number, number])[],
    key: string,
    value: Value | undefined,
  ): Marks {
    if (ranges.length === 0) return this;
    const kept: Stretch[] = [];
    const own: Stretch[] = [];
    for (const stretch of this.stretches) {
      if (stretch.key !== key) {
        kept.push(stretch);
        continue;
      }
      const end = stretch.start + stretch.len;
      let start = stretch.start;
      for (const [lo, n] of ranges) {
        const hi = lo + n;
        if (hi <= start) continue;
        if (lo >= end) break;
        if (lo > start) own.push({ ...stretch, start, len: lo - start });
        start = Math.max(start, hi);
      }
      if (start < end) own.push({ ...stretch, start, len: end - start });
    }
    if (value !== undefined)
      for (const [start, len] of ranges) own.push({ start, len, key, value });
    own.sort((a, b) => a.start - b.start);
    const merged: Stretch[] = [];
    for (const stretch of own) {
      const last = merged[merged.length - 1];
      if (
        last !== undefined &&
        last.start + last.len === stretch.start &&
        bytes(spelled(last.value), spelled(stretch.value)) === 0
      )
        merged[merged.length - 1] = { ...last, len: last.len + stretch.len };
      else merged.push(stretch);
    }
    return new Marks([...kept, ...merged]);
  }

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
      out.u32(entry);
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
      // An index into the table, not a count of items after it: a short chunk's last stretch may
      // name an entry past the bytes left.
      const entry = table[reader.u32()] ?? reader.refuse("a mark entry the section names");
      if (len === 0 || start + len > chars) reader.refuse("a stretch within its chunk");
      stretches.push({ start, len, key: entry.key, value: entry.value });
    }
    return new Marks(stretches);
  }
}
