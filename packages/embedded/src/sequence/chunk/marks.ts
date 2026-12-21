import { compare } from "../../lib/compare";
import type { Value } from "convex/values";

import { EmbeddedInvalidArgumentError, EmbeddedInvariantError } from "../../lib/error";
import type { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import { valueField, valueObject } from "../values";
import type { Chunk } from "./codec";
import type { Op } from "./op";
import { type Span, type Text } from "./text";
import { compareScalars, countScalars } from "./scalars";
import { Valued } from "./valued";
import type { Values as MarkValues } from "./values";
import type { Marks as Covered } from "../../../../../docs/spec/fields/conflicts.yaml";
import type { Diff, Rich } from "../../../../../docs/spec/fields/kinds.yaml";
import type { Valued as Held } from "../../../../../docs/spec/fields/log.yaml";

/** {@link Held} */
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

/** {@link Rich} */
export interface Shown {
  readonly from: number;
  readonly key: string;
  readonly to: number;
  readonly value: Value;
}

export interface Frame {
  readonly prefix: number;
  readonly kept: number;
  readonly chars: number;
  readonly inserted: Span | undefined;
}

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

/** {@link Diff} */
interface Track {
  readonly key: string;
  has: readonly [number, Value] | undefined;
  want: (readonly [number, number, Value])[];
  run: readonly [number, Value | undefined] | undefined;
  readonly ops: Op[];
}

type End = readonly [number, Track];

interface Merged {
  start: number;
  len: number;
  readonly key: string;
  readonly id: number;
}

export class Marks {
  constructor(readonly stretches: readonly Stretch[]) {}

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
    return out.sort((a, b) => a.from - b.from || compareScalars(a.key, b.key));
  }

  /** {@link Rich} */
  static written(this: void, value: Value): [string, Shown[]] {
    const fields = valueObject(value);
    const text = fields?.text;
    if (typeof text !== "string")
      throw new EmbeddedInvalidArgumentError("a rich text's value is { text, marks }");
    const chars = countScalars(text);
    const marks = fields?.marks ?? [];
    if (!Array.isArray(marks))
      throw new EmbeddedInvalidArgumentError("a rich text's marks are an array");
    const out: Shown[] = [];
    for (const mark of marks) {
      const key = valueField(mark, "key");
      if (valueObject(mark) === undefined || typeof key !== "string")
        throw new EmbeddedInvalidArgumentError("a mark is { from, to, key, value }");
      const from = unit(valueField(mark, "from"));
      const to = Math.min(unit(valueField(mark, "to")), chars);
      out.push({ from, key, to, value: valueField(mark, "value") ?? null });
    }
    return [text, out];
  }

  /** {@link Diff} {@link Covered} */
  static diff(
    this: void,
    view: Text,
    chunks: readonly Chunk[],
    values: readonly MarkValues[],
    frame: Frame,
    written: readonly Shown[],
  ): Op[] {
    const held = Marks.#held(chunks, values, frame, view.chars);
    const marks = Marks.#ordered(written);
    let [nextHeld, nextWritten] = [held.next(), marks.next()];
    const named = new Map<string, Track>();
    const ends: End[] = [];
    const dirty = new Set<Track>();
    const track = (key: string): Track => {
      let found = named.get(key);
      if (found === undefined)
        named.set(key, (found = { key, has: undefined, want: [], run: undefined, ops: [] }));
      dirty.add(found);
      return found;
    };
    for (;;) {
      const at = Math.min(
        nextHeld.done === true ? Number.POSITIVE_INFINITY : nextHeld.value[0],
        nextWritten.done === true ? Number.POSITIVE_INFINITY : nextWritten.value[1].from,
        ends[0]?.[0] ?? Number.POSITIVE_INFINITY,
      );
      if (at === Number.POSITIVE_INFINITY) break;
      for (let end = ends[0]; end !== undefined && end[0] === at; end = ends[0]) {
        const ended = Marks.#pop(ends);
        if (ended === undefined) break;
        if (ended.has?.[0] === at) ended.has = undefined;
        ended.want = ended.want.filter((open) => open[1] !== at);
        dirty.add(ended);
      }
      while (nextHeld.done !== true && nextHeld.value[0] === at) {
        const [from, to, key, value] = nextHeld.value;
        if (from < to) {
          const found = track(key);
          found.has = [to, value];
          Marks.#push(ends, [to, found]);
        }
        nextHeld = held.next();
      }
      while (nextWritten.done !== true && nextWritten.value[1].from === at) {
        const [index, mark] = nextWritten.value;
        if (mark.from < mark.to) {
          const found = track(mark.key);
          found.want.push([index, mark.to, mark.value]);
          Marks.#push(ends, [mark.to, found]);
        }
        nextWritten = marks.next();
      }
      for (const found of dirty) Marks.#settle(found, at, view, frame);
      dirty.clear();
    }
    return [...named.values()]
      .sort((a, b) => compareScalars(a.key, b.key))
      .flatMap((found) => found.ops);
  }

  /** {@link Diff} */
  static *#held(
    chunks: readonly Chunk[],
    values: readonly MarkValues[],
    frame: Frame,
    old: number,
  ): Generator<readonly [number, number, string, Value]> {
    const shift = frame.chars - old;
    let [at, base] = [0, 0];
    for (let chunk = chunks[at]; chunk !== undefined && base < frame.prefix; chunk = chunks[at]) {
      for (const stretch of Marks.#sorted(chunk)) {
        const start = base + stretch.start;
        if (start < frame.prefix)
          yield [
            start,
            Math.min(start + stretch.len, frame.prefix),
            stretch.key,
            Valued.lookup(values, stretch.id),
          ];
      }
      base += chunk.text.chars;
      at += 1;
    }
    for (let before = chunks[at - 1]; before !== undefined && base > frame.kept;) {
      base -= before.text.chars;
      at -= 1;
      before = chunks[at - 1];
    }
    for (let chunk = chunks[at]; chunk !== undefined; chunk = chunks[at]) {
      for (const stretch of Marks.#sorted(chunk)) {
        const start = base + stretch.start;
        const end = start + stretch.len;
        if (end > frame.kept)
          yield [
            Math.max(start, frame.kept) + shift,
            end + shift,
            stretch.key,
            Valued.lookup(values, stretch.id),
          ];
      }
      base += chunk.text.chars;
      at += 1;
    }
  }

  static #sorted(chunk: Chunk): Stretch[] {
    return chunk.marks.stretches
      .filter((stretch) => stretch.len > 0)
      .sort((a, b) => a.start - b.start);
  }

  /** {@link Diff} */
  static *#ordered(marks: readonly Shown[]): Generator<readonly [number, Shown]> {
    let order: number[] | undefined;
    let last = 0;
    for (const mark of marks) {
      if (mark.from < last) {
        order = marks
          .map((_, at) => at)
          .sort((a, b) => (marks[a]?.from ?? 0) - (marks[b]?.from ?? 0));
        break;
      }
      last = mark.from;
    }
    for (let next = 0; next < marks.length; next++) {
      const at = order === undefined ? next : (order[next] ?? marks.length);
      const mark = marks[at];
      if (mark !== undefined) yield [at, mark];
    }
  }

  static #settle(track: Track, at: number, view: Text, frame: Frame): void {
    let top: readonly [number, number, Value] | undefined;
    for (const open of track.want) if (top === undefined || open[0] > top[0]) top = open;
    const want = top?.[2];
    const differs = !equal(want, track.has?.[1]);
    if (track.run !== undefined) {
      if (differs && equal(track.run[1], want)) return;
      track.ops.push({
        kind: "mark",
        key: track.key,
        value: track.run[1],
        spans: Marks.#keys(view, frame, [track.run[0], at, undefined]),
      });
      track.run = undefined;
    }
    if (differs) track.run = [at, want];
  }

  static #push(heap: End[], end: End): void {
    heap.push(end);
    for (let at = heap.length - 1; at > 0;) {
      const up = (at - 1) >> 1;
      const [parent, child] = [heap[up], heap[at]];
      if (parent === undefined || child === undefined || parent[0] <= child[0]) break;
      [heap[up], heap[at]] = [child, parent];
      at = up;
    }
  }

  static #pop(heap: End[]): Track | undefined {
    const top = heap[0];
    const last = heap.pop();
    if (last === undefined || heap.length === 0) return top?.[1];
    heap[0] = last;
    for (let at = 0; ;) {
      const left = 2 * at + 1;
      let low = at;
      if ((heap[left]?.[0] ?? Number.POSITIVE_INFINITY) < (heap[low]?.[0] ?? 0)) low = left;
      if ((heap[left + 1]?.[0] ?? Number.POSITIVE_INFINITY) < (heap[low]?.[0] ?? 0)) low = left + 1;
      const [here, below] = [heap[at], heap[low]];
      if (low === at || here === undefined || below === undefined) break;
      [heap[at], heap[low]] = [below, here];
      at = low;
    }
    return top?.[1];
  }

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

  write(out: Bytes, chars: number): void {
    const sorted: Merged[] = this.stretches
      .filter((stretch) => stretch.len > 0)
      .map((stretch) => ({ ...stretch }));
    if (sorted.length === 0) {
      out.count(0);
      return;
    }
    sorted.sort(
      (a, b) => compareScalars(a.key, b.key) || compare(a.start, b.start) || compare(a.id, b.id),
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
    merged.sort((a, b) => compare(a.start, b.start) || compareScalars(a.key, b.key));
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
    order.sort((a, b) => compare(a.stretch.start, b.stretch.start) || a.entry - b.entry);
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
      const entry = table[reader.u32()] ?? reader.refuse("a mark entry the section names");
      if (len === 0 || start + len > chars) reader.refuse("a stretch within its chunk");
      stretches.push({ start, len, key: entry.key, id: entry.id });
    }
    return new Marks(stretches);
  }
}
