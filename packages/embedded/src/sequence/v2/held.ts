/**
 * A container's overrides or FIX 4 marks (architecture v2 §3.5), by writer and then by the seq each
 * was placed at: a branch reads only its writer's placed past its floor, and expiry takes a
 * writer's oldest, so neither costs what the other writers hold. A clone shares each writer's
 * list, and either copies a list before it changes it.
 *
 * A branch's floor is the fixpoint of lowering a pin to the least floor among the entries placed
 * past it (`floor`). Beside the entries it keeps each writer's suffix minima: the entries whose
 * floor is below every later one's, so the least floor past any seq is the first of them past it,
 * and each step of the fixpoint is one search, whatever the writer holds above the floor.
 * `crates/sequence/src/v2/held.rs` is the same.
 */
import type { Writer } from "../id";
import type { Override } from "./frame";
import type { Mark } from "./text";

/** What a container holds per writer, read off each entry. */
export interface Track<T> {
  writer(held: T): Writer;
  seq(held: T): number;
  /** The floor of the record that placed it. */
  pin(held: T): number;
  /** The same entry, its writer `writer`. */
  with(held: T, writer: Writer): T;
}

/** A list of entries a caller reads whole: an array, or a container's index. */
export type Listed<T> = Iterable<T> & { readonly length: number };

export const OVERRIDE: Track<Override> = {
  writer: (held) => held.writer,
  seq: (held) => held.placed.seq,
  pin: (held) => held.pin,
  with: (held, writer) => ({ ...held, writer }),
};

export const MARK: Track<Mark> = {
  writer: (held) => held.writer,
  seq: (held) => held.seq,
  pin: (held) => held.seq,
  with: (held, writer) => ({ ...held, writer }),
};

interface List<T> {
  readonly writer: Writer;
  /** By seq, then as they came. */
  entries: T[];
  /** The suffix minima by pin: their pins rise with their seqs. */
  minima: T[];
  /** The index that may change it in place. */
  readonly owner: object;
}

export class Held<T> implements Iterable<T> {
  #lists = new Map<string, List<T>>();
  #owner: object = {};
  #length = 0;

  constructor(
    private readonly track: Track<T>,
    values: Iterable<T> = [],
  ) {
    const touched = new Set<List<T>>();
    for (const held of values) {
      const list = this.#own(this.track.writer(held));
      list.entries.splice(this.#above(list.entries, this.track.seq(held)), 0, held);
      touched.add(list);
      this.#length += 1;
    }
    for (const list of touched) this.#minimize(list);
  }

  get length(): number {
    return this.#length;
  }

  clone(): Held<T> {
    const out = new Held(this.track);
    out.#lists = new Map(this.#lists);
    out.#length = this.#length;
    this.#owner = {};
    return out;
  }

  *[Symbol.iterator](): Iterator<T> {
    for (const list of this.#lists.values()) yield* list.entries;
  }

  /** The writers holding any. */
  writers(): Writer[] {
    return Array.from(this.#lists.values(), (list) => list.writer);
  }

  /** `writer`'s, oldest first. */
  of(writer: Writer): readonly T[] {
    return this.#lists.get(writer.hex)?.entries ?? [];
  }

  /** `writer`'s placed past `seq`, oldest first. */
  after(writer: Writer, seq: number): readonly T[] {
    const entries = this.of(writer);
    return entries.slice(this.#above(entries, seq));
  }

  push(held: T): void {
    const list = this.#own(this.track.writer(held));
    const seq = this.track.seq(held);
    const at = this.#above(list.entries, seq);
    list.entries.splice(at, 0, held);
    this.#length += 1;
    if (at < list.entries.length - 1) {
      this.#minimize(list);
      return;
    }
    const pin = this.track.pin(held);
    const minima = list.minima;
    while (minima.length > 0 && this.track.pin(minima[minima.length - 1] as T) >= pin) minima.pop();
    minima.push(held);
  }

  /**
   * The floor `writer`'s branch stands on for a record of floor `pin`: `pin` lowered to the least
   * floor among its entries placed past it, until none placed past it is lower.
   */
  floor(writer: Writer, pin: number): number {
    const minima = this.#lists.get(writer.hex)?.minima ?? [];
    let floor = pin;
    for (;;) {
      const least = minima[this.#above(minima, floor)];
      if (least === undefined || this.track.pin(least) >= floor) return floor;
      floor = this.track.pin(least);
    }
  }

  /** Take out `writer`'s placed at or below `seq`, oldest first. */
  take(writer: Writer, seq: number): T[] {
    const held = this.#lists.get(writer.hex);
    if (held === undefined) return [];
    const count = this.#above(held.entries, seq);
    if (count === 0) return [];
    const list = this.#own(writer);
    const out = list.entries.slice(0, count);
    list.entries = list.entries.slice(count);
    list.minima = list.minima.slice(this.#above(list.minima, seq));
    this.#length -= count;
    if (list.entries.length === 0) this.#lists.delete(writer.hex);
    return out;
  }

  /** Every entry of `from` becomes `to`'s, in the order they held. */
  rename(from: Writer, to: Writer): void {
    const moved = this.take(from, Number.POSITIVE_INFINITY);
    if (moved.length === 0) return;
    const list = this.#own(to);
    for (const held of moved) {
      const renamed = this.track.with(held, to);
      list.entries.splice(this.#above(list.entries, this.track.seq(renamed)), 0, renamed);
    }
    this.#length += moved.length;
    this.#minimize(list);
  }

  /** `writer`'s list to change: copied first when a clone may still read it. */
  #own(writer: Writer): List<T> {
    const held = this.#lists.get(writer.hex);
    if (held?.owner === this.#owner) return held;
    const own: List<T> = {
      writer,
      entries: held === undefined ? [] : [...held.entries],
      minima: held === undefined ? [] : [...held.minima],
      owner: this.#owner,
    };
    this.#lists.set(writer.hex, own);
    return own;
  }

  /** The first index in `entries` placed past `seq`. */
  #above(entries: readonly T[], seq: number): number {
    let low = 0;
    let high = entries.length;
    while (low < high) {
      const middle = (low + high) >>> 1;
      if (this.track.seq(entries[middle] as T) <= seq) low = middle + 1;
      else high = middle;
    }
    return low;
  }

  #minimize(list: List<T>): void {
    const minima: T[] = [];
    let least = Number.POSITIVE_INFINITY;
    for (let at = list.entries.length - 1; at >= 0; at--) {
      const held = list.entries[at] as T;
      if (this.track.pin(held) < least) {
        least = this.track.pin(held);
        minima.push(held);
      }
    }
    list.minima = minima.reverse();
  }
}
