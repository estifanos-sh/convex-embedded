/**
 * A chunk's mark section (wmarkspike.md, build3.md §9): positional stretches over its chars, each
 * naming an entry of a table of mark keys and value ids.
 *
 * ```text
 * marks   = uv(0)                                   -- unmarked: 1 B
 *         | uv(entries) (lp(key) uv(id))* uv(stretches) (u32(gap) u32(len) uv(entry))*
 * ```
 *
 * A stretch names its value by the id the field's values give it (`values.ts`, {@link Valued}),
 * so a chunk's size is its chars' and keys' whatever its marks' values hold. The spelling is
 * canonical whatever order or splitting the stretches stand in: adjacent stretches of one key and
 * id are one, stretches sort by start then entry, and the table holds its entries in first
 * appearance in char order, a start's entries by their mark key's bytes.
 * `crates/sequence/src/chunk/marks.rs` is the same.
 */
import type { Value } from "convex/values";

import { EmbeddedInvalidArgumentError, EmbeddedInvariantError } from "../../lib/error";
import type { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import { Values } from "../values";
import type { Chunk } from "./codec";
import type { Op } from "./op";
import { Scalars, type Span, type Text } from "./text";
import { Valued } from "./valued";
import type { Values as MarkValues } from "./values";
import type { Marks as Covered } from "../../../../../docs/spec/fields/conflicts.yaml";
import type { Diff, Rich } from "../../../../../docs/spec/fields/kinds.yaml";
import type { Valued as Held } from "../../../../../docs/spec/fields/log.yaml";

/** Chars `start` to `start + len` of a chunk hold the value the field's values give `id`, under
 * mark `key` ({@link Held}). */
export interface Stretch {
  readonly start: number;
  readonly len: number;
  readonly key: string;
  readonly id: number;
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

/** One mark of a rich text's value: chars `from` to `to` hold `value` under `key` ({@link Rich}). */
export interface Shown {
  readonly from: number;
  readonly key: string;
  readonly to: number;
  readonly value: Value;
}

/** Where a text diff cut its view: the chars it kept before the window, the view's first char it
 * kept after it, the written chars and the key span its insert minted. */
export interface Frame {
  readonly prefix: number;
  readonly kept: number;
  readonly chars: number;
  readonly inserted: Span | undefined;
}

/** One key's marks as disjoint stretches by `from`. */
export type Stretches = (readonly [number, number, Value])[];

const unit = (value: Value | undefined): number => {
  if (typeof value === "number" && Number.isInteger(value) && value >= 0 && value < 2 ** 32)
    return value;
  throw new EmbeddedInvalidArgumentError(
    "a mark's from and to are character offsets: nonnegative integers",
  );
};

const equal = (a: Value | undefined, b: Value | undefined): boolean =>
  a === undefined || b === undefined ? a === b : bytes(spelled(a), spelled(b)) === 0;

/** What `stretches` hold at each position asked, asked in order. */
class Cursor {
  #at = 0;

  constructor(readonly stretches: Stretches) {}

  at(position: number): Value | undefined {
    while ((this.stretches[this.#at]?.[1] ?? Number.POSITIVE_INFINITY) <= position) this.#at += 1;
    const stretch = this.stretches[this.#at];
    return stretch !== undefined && stretch[0] <= position ? stretch[2] : undefined;
  }
}

interface Merged {
  start: number;
  len: number;
  readonly key: string;
  readonly id: number;
}

export class Marks {
  constructor(readonly stretches: readonly Stretch[]) {}

  /** A rich text's marks from its chunks in router order, each value as `values` holds its id:
   * each a maximal run of one key's one value, by `from`, then key. */
  static shown(this: void, chunks: readonly Chunk[], values: readonly MarkValues[]): Shown[] {
    const keyed = new Map<string, Stretches>();
    let base = 0;
    for (const chunk of chunks) {
      for (const stretch of chunk.marks.stretches) {
        if (stretch.len === 0) continue;
        let held = keyed.get(stretch.key);
        if (held === undefined) keyed.set(stretch.key, (held = []));
        held.push([
          base + stretch.start,
          base + stretch.start + stretch.len,
          Valued.lookup(values, stretch.id),
        ]);
      }
      base += chunk.text.chars;
    }
    return Marks.merged(keyed);
  }

  /** Each key's stretches, from wherever in the text they stand, as {@link shown} renders them:
   * each a maximal run of one key's one value, by `from`, then key. */
  static merged(this: void, keyed: ReadonlyMap<string, Stretches>): Shown[] {
    const out: Shown[] = [];
    for (const [key, held] of keyed) {
      held.sort((a, b) => a[0] - b[0]);
      let last: [number, number, Value] | undefined;
      for (const [from, to, value] of held) {
        if (last !== undefined && last[1] === from && equal(last[2], value)) {
          last[1] = to;
          continue;
        }
        if (last !== undefined) out.push({ from: last[0], key, to: last[1], value: last[2] });
        last = [from, to, value];
      }
      if (last !== undefined) out.push({ from: last[0], key, to: last[1], value: last[2] });
    }
    return out.sort((a, b) => a.from - b.from || Scalars.compare(a.key, b.key));
  }

  /** A rich text's written value: its text and its marks in their written order, each `to` held
   * within the text; refused unless it is `{ text, marks }` with marks `{ from, to, key, value }`
   * ({@link Rich}). */
  static written(this: void, value: Value): [string, Shown[]] {
    const fields = Values.object(value);
    const text = fields?.text;
    if (typeof text !== "string")
      throw new EmbeddedInvalidArgumentError("a rich text's value is { text, marks }");
    const chars = Scalars.count(text);
    const marks = fields?.marks ?? [];
    if (!Array.isArray(marks))
      throw new EmbeddedInvalidArgumentError("a rich text's marks are an array");
    const out: Shown[] = [];
    for (const mark of marks) {
      const key = Values.get(mark, "key");
      if (Values.object(mark) === undefined || typeof key !== "string")
        throw new EmbeddedInvalidArgumentError("a mark is { from, to, key, value }");
      const from = unit(Values.get(mark, "from"));
      const to = Math.min(unit(Values.get(mark, "to")), chars);
      out.push({ from, key, to, value: Values.get(mark, "value") ?? null });
    }
    return [text, out];
  }

  /** The marks a rich text's diff authors after its text's ({@link Diff}): per key, in key order,
   * each maximal run whose written mark differs from what renders after the text's ops (`held`
   * on the chars `frame` kept, none on those it inserted), a mark of the written value, or none,
   * over the keys of its chars ({@link Covered}). */
  static diff(
    this: void,
    view: Text,
    held: readonly Shown[],
    frame: Frame,
    written: readonly Shown[],
  ): Op[] {
    const shift = frame.chars - view.chars;
    const after = new Map<string, Stretches>();
    const want = new Map<string, Shown[]>();
    for (const mark of held) {
      let stretches = after.get(mark.key);
      if (stretches === undefined) after.set(mark.key, (stretches = []));
      if (mark.from < frame.prefix)
        stretches.push([mark.from, Math.min(mark.to, frame.prefix), mark.value]);
      if (mark.to > frame.kept)
        stretches.push([Math.max(mark.from, frame.kept) + shift, mark.to + shift, mark.value]);
    }
    for (const mark of written) {
      let marks = want.get(mark.key);
      if (marks === undefined) want.set(mark.key, (marks = []));
      marks.push(mark);
    }
    const keys = [...new Set([...after.keys(), ...want.keys()])].sort(Scalars.compare);
    const ops: Op[] = [];
    for (const key of keys) {
      const has = after.get(key) ?? [];
      const wants = Marks.#painted(want.get(key) ?? []);
      const cuts = new Set<number>([0, frame.chars]);
      for (const [from, to] of [...has, ...wants]) {
        cuts.add(from);
        cuts.add(to);
      }
      const sorted = [...cuts].sort((a, b) => a - b);
      const [hasAt, wantAt] = [new Cursor(has), new Cursor(wants)];
      let run: [number, number, Value | undefined] | undefined;
      const flush = (): void => {
        if (run !== undefined)
          ops.push({ kind: "mark", key, value: run[2], spans: Marks.#keys(view, frame, run) });
        run = undefined;
      };
      for (let at = 0; at + 1 < sorted.length; at++) {
        const from = sorted[at] ?? 0;
        const to = sorted[at + 1] ?? 0;
        const value = wantAt.at(from);
        if (equal(value, hasAt.at(from))) flush();
        else if (run !== undefined && run[1] === from && equal(run[2], value)) run[1] = to;
        else {
          flush();
          run = [from, to, value];
        }
      }
      flush();
    }
    return ops;
  }

  /** One key's written marks as disjoint stretches, a later one over an earlier where they
   * overlap: a sweep over their ends, the latest mark open at each holding it. */
  static #painted(marks: readonly Shown[]): Stretches {
    const ends: (readonly [number, number])[] = [];
    marks.forEach((mark, order) => {
      if (mark.from < mark.to) ends.push([mark.from, order], [mark.to, -1 - order]);
    });
    ends.sort((a, b) => a[0] - b[0]);
    const open = new Set<number>();
    const heap: number[] = [];
    const out: Stretches = [];
    let at = 0;
    while (at < ends.length) {
      const position = ends[at]?.[0] ?? 0;
      for (; at < ends.length && ends[at]?.[0] === position; at++) {
        const order = ends[at]?.[1] ?? 0;
        if (order >= 0) {
          open.add(order);
          Marks.#push(heap, order);
        } else open.delete(-1 - order);
      }
      while (heap.length > 0 && !open.has(heap[0] ?? 0)) Marks.#pop(heap);
      const top = heap[0];
      const next = ends[at]?.[0];
      if (top === undefined || next === undefined) continue;
      const value = marks[top]?.value ?? null;
      const last = out[out.length - 1];
      if (last !== undefined && last[1] === position && equal(last[2], value))
        out[out.length - 1] = [last[0], next, value];
      else out.push([position, next, value]);
    }
    return out;
  }

  static #push(heap: number[], order: number): void {
    heap.push(order);
    for (let at = heap.length - 1; at > 0;) {
      const up = (at - 1) >> 1;
      if ((heap[up] ?? 0) >= (heap[at] ?? 0)) break;
      [heap[up], heap[at]] = [heap[at] ?? 0, heap[up] ?? 0];
      at = up;
    }
  }

  static #pop(heap: number[]): void {
    const last = heap.pop();
    if (last === undefined || heap.length === 0) return;
    heap[0] = last;
    for (let at = 0; ;) {
      const left = 2 * at + 1;
      let top = at;
      if (left < heap.length && (heap[left] ?? 0) > (heap[top] ?? 0)) top = left;
      if (left + 1 < heap.length && (heap[left + 1] ?? 0) > (heap[top] ?? 0)) top = left + 1;
      if (top === at) return;
      [heap[top], heap[at]] = [heap[at] ?? 0, heap[top] ?? 0];
      at = top;
    }
  }

  /** The keys of the written chars `from` to `to`: the view's where the text's diff kept them, the
   * insert's where it inserted them. */
  static #keys(view: Text, frame: Frame, [from, to]: readonly [number, number, unknown]): Span[] {
    const shift = frame.chars - view.chars;
    const inserted = frame.inserted;
    const end = frame.prefix + (inserted?.len ?? 0);
    const out: Span[] = [];
    if (from < frame.prefix) out.push(...view.spans(from, Math.min(to, frame.prefix)));
    if (inserted !== undefined && to > frame.prefix && from < end) {
      const lo = Math.max(from, frame.prefix);
      const hi = Math.min(to, end);
      out.push({ run: inserted.run, off: inserted.off + lo - frame.prefix, len: hi - lo });
    }
    if (to > end) out.push(...view.spans(Math.max(from, end) - shift, to - shift));
    return out;
  }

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

  /** The ids of mark `key`'s stretches that touch or cover chars of `ranges` (each a start and a
   * length, in order and apart), by start. */
  touching(ranges: readonly (readonly [number, number])[], key: string): number[] {
    const found = this.stretches.filter((stretch) => {
      if (stretch.len === 0 || stretch.key !== key) return false;
      let [lo, hi] = [0, ranges.length];
      while (lo < hi) {
        const mid = (lo + hi) >>> 1;
        const [at, len] = ranges[mid] ?? [0, 0];
        if (at + len < stretch.start) lo = mid + 1;
        else hi = mid;
      }
      const range = ranges[lo];
      return range !== undefined && range[0] <= stretch.start + stretch.len;
    });
    return found.sort((a, b) => a.start - b.start).map((stretch) => stretch.id);
  }

  /** Chars of `ranges` (each a start and a length, in order and apart) take the value of `id`
   * under mark `key`, or lose the key when there is none: the last paint of a char and key
   * stands. */
  paint(
    ranges: readonly (readonly [number, number])[],
    key: string,
    id: number | undefined,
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
    if (id !== undefined) for (const [start, len] of ranges) own.push({ start, len, key, id });
    own.sort((a, b) => a.start - b.start);
    const merged: Stretch[] = [];
    for (const stretch of own) {
      const last = merged[merged.length - 1];
      if (last !== undefined && last.start + last.len === stretch.start && last.id === stretch.id)
        merged[merged.length - 1] = { ...last, len: last.len + stretch.len };
      else merged.push(stretch);
    }
    return new Marks([...kept, ...merged]);
  }

  /** The section of a chunk of `chars` chars, in the canonical spelling. */
  write(out: Bytes, chars: number): void {
    const sorted: Merged[] = this.stretches
      .filter((stretch) => stretch.len > 0)
      .map((stretch) => ({ ...stretch }));
    if (sorted.length === 0) {
      out.count(0);
      return;
    }
    sorted.sort(
      (a, b) => Scalars.compare(a.key, b.key) || sign(a.start, b.start) || sign(a.id, b.id),
    );
    const merged: Merged[] = [];
    for (const stretch of sorted) {
      if (stretch.start + stretch.len > chars)
        throw new EmbeddedInvariantError("sequence: a mark past its chunk's chars");
      const last = merged[merged.length - 1];
      if (last !== undefined && last.key === stretch.key) {
        if (stretch.start < last.start + last.len)
          throw new EmbeddedInvariantError("sequence: two stretches of one mark key overlap");
        if (stretch.start === last.start + last.len && last.id === stretch.id) {
          last.len += stretch.len;
          continue;
        }
      }
      merged.push({ ...stretch });
    }
    merged.sort((a, b) => sign(a.start, b.start) || Scalars.compare(a.key, b.key));
    const table: Merged[] = [];
    const slots = new Map<string, number>();
    const entries: number[] = [];
    for (const stretch of merged) {
      const name = `${stretch.key}\u0000${stretch.id}`;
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
      out.u32(entry.id);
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
    const table: { key: string; id: number }[] = [];
    for (let at = 0; at < n; at++) {
      const key = reader.str();
      table.push({ key, id: reader.u32() });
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
      stretches.push({ start, len, key: entry.key, id: entry.id });
    }
    return new Marks(stretches);
  }
}
