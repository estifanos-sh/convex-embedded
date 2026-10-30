/**
 * A container's overrides or own-authored-delete marks ({@link Branches}), by
 * writer and then by the seq each was placed at: a branch reads only its writer's placed past its
 * floor, and expiry takes a writer's oldest, so neither costs what the other writers hold. A clone
 * shares each writer's list, and either copies a list before it changes it.
 *
 * A branch's floor is the fixpoint of lowering a pin to the least floor among the entries placed
 * past it (`floor`). Beside the entries it keeps each writer's suffix minima: the entries whose
 * floor is below every later one's, so the least floor past any seq is the first of them past it,
 * and each step of the fixpoint is one search, whatever the writer holds above the floor.
 * `crates/sequence/src/v2/held.rs` is the same, but for `Outside`, which only a deployment's head
 * reads through.
 */
import type { Id, Writer } from "../id";
import { Starts } from "../starts";
import type { Override } from "./frame";
import type { Own } from "./integrate";
import type { Mark } from "./text";
import type { Branches } from "../../../../../docs/spec/fields/conflicts.yaml";
import type { Named } from "../../../../../docs/spec/fields/drops.yaml";

/** What a container holds per writer, read off each entry. */
export interface Track<T> {
  writer(held: T): Writer;
  seq(held: T): number;
  /** The floor of the record that placed it. */
  pin(held: T): number;
  /** The ids it carries or names, which no purge takes while it stands ({@link Named}). */
  names(held: T): readonly (Id | undefined)[];
  /** The same entry, its writer `writer`. */
  with(held: T, writer: Writer): T;
}

/** A list of entries a caller reads whole: an array, or a container's index. */
export type Listed<T> = Iterable<T> & { readonly length: number };

/**
 * What an index holds of the writers it has not loaded: a deployment's head loads only the
 * writers its batch places or expires (`Standing`), and of the rest only `names` and `least`, which
 * read across every writer, ask. The device holds every writer, so it has none.
 */
export interface Outside {
  /** Whether an entry of a writer not loaded carries or names any of `first..first + len`. */
  names(first: Id, len: number): boolean;
  /** Whether `names` answers `first..first + len` without a load. */
  cover(first: Id, len: number): boolean;
  /** The least floor an entry of a writer not loaded was placed on; `Infinity` when none. */
  least(): number;
}

class Overrides implements Track<Override> {
  writer(held: Override): Writer {
    return held.writer;
  }

  seq(held: Override): number {
    return held.placed.seq;
  }

  pin(held: Override): number {
    return held.pin;
  }

  names(held: Override): readonly (Id | undefined)[] {
    return [held.first, held.under.kind === "after" ? held.under.id : undefined];
  }

  with(held: Override, writer: Writer): Override {
    return { ...held, writer };
  }
}

class Marked implements Track<Mark> {
  writer(held: Mark): Writer {
    return held.writer;
  }

  seq(held: Mark): number {
    return held.seq;
  }

  pin(held: Mark): number {
    return held.seq;
  }

  names(): readonly (Id | undefined)[] {
    return [];
  }

  with(held: Mark, writer: Writer): Mark {
    return { ...held, writer };
  }
}

export const OVERRIDE: Track<Override> = new Overrides();

export const MARK: Track<Mark> = new Marked();

class Owned implements Track<Own> {
  writer(held: Own): Writer {
    return held.writer;
  }

  seq(held: Own): number {
    return held.seq;
  }

  pin(held: Own): number {
    return held.seq;
  }

  names(): readonly (Id | undefined)[] {
    return [];
  }

  with(held: Own, writer: Writer): Own {
    return { ...held, writer };
  }
}

export const OWN: Track<Own> = new Owned();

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
  /** The ids the entries carry or name, by writer: each clock with how many do. */
  #named = new Map<string, Starts>();
  #outside: Outside | undefined;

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
      this.#name(held, 1);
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
    out.#named = new Map(Array.from(this.#named, ([writer, starts]) => [writer, starts.clone()]));
    out.#outside = this.#outside;
    this.#owner = {};
    return out;
  }

  *[Symbol.iterator](): Iterator<T> {
    for (const list of this.#lists.values()) yield* list.entries;
  }

  /** Read the writers this index has not loaded through `outside`. */
  reach(outside: Outside): void {
    this.#outside = outside;
  }

  /** The writers holding any, of those loaded. */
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
    this.#name(held, 1);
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
    for (const held of out) this.#name(held, -1);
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
      this.#name(renamed, 1);
    }
    this.#length += moved.length;
    this.#minimize(list);
  }

  /** The least floor any entry was placed on; `Infinity` when none stands. */
  least(): number {
    let out = this.#outside?.least() ?? Number.POSITIVE_INFINITY;
    for (const list of this.#lists.values()) {
      const first = list.minima[0];
      if (first !== undefined) out = Math.min(out, this.track.pin(first));
    }
    return out;
  }

  /** Whether an entry carries or names any of the ids `first..first + len`. */
  names(first: Id, len: number): boolean {
    if (len <= 0) return false;
    const below = this.#named.get(first.writer.hex)?.below(first.clock + len - 1);
    if (below !== undefined && below >= first.clock) return true;
    return this.#outside?.names(first, len) ?? false;
  }

  cover(first: Id, len: number): boolean {
    return this.#outside?.cover(first, len) ?? true;
  }

  /** Count `held`'s names `by` more (`1`) or fewer (`-1`). */
  #name(held: T, by: number): void {
    for (const id of this.track.names(held)) {
      if (id === undefined) continue;
      let starts = this.#named.get(id.writer.hex);
      if (starts === undefined) this.#named.set(id.writer.hex, (starts = new Starts()));
      const count = (starts.below(id.clock) === id.clock ? (starts.floor(id.clock) ?? 0) : 0) + by;
      if (count > 0) starts.set(id.clock, count);
      else starts.unfile(id.clock, id.clock);
    }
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
