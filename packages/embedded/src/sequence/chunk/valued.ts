import type { Value } from "convex/values";

import { EmbeddedInvariantError } from "../../lib/error";
import type { Reader } from "../../lib/reader";
import type { Writer as Bytes } from "../../lib/writer";
import type { Counts } from "./counts";
import type { Bound, Next } from "./fold";
import type { Inc } from "./key";
import { Values } from "./values";

/** One value chunk as the directory names it: its number, the least id it may hold and the fold
 * that last wrote it. */
export interface Shelf {
  readonly number: Inc;
  readonly first: number;
  readonly version: number;
}

const unvalued = (): never => {
  throw new EmbeddedInvariantError("sequence: a mark's value the field's values hold");
};

/** What {@link Valued.apply} wrote: the value chunks it changed or made, and those it emptied. */
export interface Applied {
  readonly written: Values[];
  readonly dropped: Inc[];
}

/** A rich text's value chunks in id order, and the ids given. */
export class Valued {
  constructor(
    public given = 0,
    readonly shelves: Shelf[] = [],
  ) {}

  /** An id for a value an op gives, past every id given and `last`, the last value chunk's
   * last. */
  give(last: number): number {
    this.given = Math.max(this.given, last) + 1;
    return this.given;
  }

  /** A rich text's first value directory: one empty chunk, numbered `number`. */
  static empty(this: void, number: Inc): Valued {
    return new Valued(0, [{ number, first: 1, version: 0 }]);
  }

  /** The value chunk that holds `id` if any does. */
  find(id: number): Inc | undefined {
    let [lo, hi] = [0, this.shelves.length];
    while (lo < hi) {
      const mid = (lo + hi) >>> 1;
      if ((this.shelves[mid]?.first ?? 0) <= id) lo = mid + 1;
      else hi = mid;
    }
    return this.shelves[Math.max(lo - 1, 0)]?.number;
  }

  /** The value chunks `counts` reaches: those of each id whose entry it changes. */
  reached(counts: Counts): Inc[] {
    const out = new Set<Inc>();
    for (const [id] of counts.changed) {
      const number = this.find(id);
      if (number !== undefined) out.add(number);
    }
    return [...out].sort((a, b) => a - b);
  }

  /** `counts` added to the entries `read` answers the value chunks of, an entry left at none
   * dropped: a chunk past `bound`'s bytes split in halves by id, the new numbered past `next`,
   * each written at `version`; a chunk left empty dropped, but the directory's only one. */
  apply(
    counts: Counts,
    read: (number: Inc) => Values,
    bound: Bound,
    next: Next,
    version: number,
  ): Applied {
    const held = new Map<Inc, Values>();
    for (const [id, count] of counts.changed) {
      const number = this.find(id) ?? unvalued();
      let values = held.get(number);
      if (values === undefined) held.set(number, (values = read(number)));
      const at = values.place(id);
      const entry = values.entries[at];
      if (entry?.id !== id) return unvalued();
      const refs = entry.refs + count;
      if (refs < 0) return unvalued();
      if (refs === 0) values.entries.splice(at, 1);
      else entry.refs = refs;
    }
    const written: Values[] = [];
    const dropped: Inc[] = [];
    for (const [number, values] of [...held].sort((a, b) => a[0] - b[0])) {
      const rank = this.shelves.findIndex((shelf) => shelf.number === number);
      const shelf = this.shelves[rank] ?? unvalued();
      if (values.entries.length === 0 && this.shelves.length > 1) {
        this.shelves.splice(rank, 1);
        dropped.push(number);
        continue;
      }
      const made = [values];
      for (let at = 0; at < made.length;) {
        const each = made[at] ?? unvalued();
        if (each.entries.length < 2 || each.encode().length <= bound.bytes) {
          at += 1;
          continue;
        }
        const half = each.entries.splice(each.entries.length >> 1);
        next.inc += 1;
        made.splice(at + 1, 0, new Values(next.inc, half));
      }
      this.shelves.splice(
        rank,
        1,
        ...made.map((each, part) => ({
          number: each.number,
          first: part === 0 ? shelf.first : (each.entries[0]?.id ?? 0),
          version,
        })),
      );
      written.push(...made);
    }
    return { written, dropped };
  }

  clone(): Valued {
    return new Valued(this.given, [...this.shelves]);
  }

  write(out: Bytes): void {
    out.u32(this.given);
    out.count(this.shelves.length);
    for (const shelf of this.shelves) {
      out.u32(shelf.number);
      out.u32(shelf.first);
      out.u32(shelf.version);
    }
  }

  static read(this: void, reader: Reader): Valued {
    const given = reader.u32();
    const n = reader.count();
    const shelves: Shelf[] = [];
    for (let at = 0; at < n; at++)
      shelves.push({ number: reader.u32(), first: reader.u32(), version: reader.u32() });
    return new Valued(given, shelves);
  }

  /** The value `id` names among `values`, value chunks in id order. */
  static lookup(this: void, values: readonly Values[], id: number): Value {
    let [lo, hi] = [0, values.length];
    while (lo < hi) {
      const mid = (lo + hi) >>> 1;
      const entries = values[mid]?.entries ?? [];
      const last = entries[entries.length - 1];
      if (last === undefined || last.id < id) lo = mid + 1;
      else hi = mid;
    }
    return values[lo]?.get(id) ?? unvalued();
  }
}
