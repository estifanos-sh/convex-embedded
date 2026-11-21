import { EmbeddedInvariantError } from "../../lib/error";
import type { Reader } from "../../lib/reader";
import type { Writer as Bytes } from "../../lib/writer";
import { WRITER, Writer } from "../id";
import { Codec, type Writers } from "../codec";
import { Frontier } from "./row";
import type { Work } from "./work";
import type {
  Filter,
  Pending,
  Purged,
  Seed,
  Withheld,
} from "../../../../../docs/spec/fields/merge.yaml";

export const NONE = 0xffff_ffff;

export const FLOOR = 0;

/** {@link Pending} */
export const PENDING = Number.MAX_SAFE_INTEGER;

interface Meta {
  readonly writer: number;
  readonly counter: number;
  stamp: number;
  sum: number;
  pending: boolean;
}

export type Order = readonly [number, string, number, number];

export interface Dot {
  readonly writer: number;
  readonly counter: number;
}

export const NOBODY: Dot = { writer: NONE, counter: 0 };

const missing = (): never => {
  throw new EmbeddedInvariantError("a fold's row it does not hold");
};

const writeCounters = (
  out: Bytes,
  ids: Writers,
  counters: readonly (readonly [Writer, number])[],
): void => {
  out.count(counters.length);
  for (const [writer, counter] of counters) {
    ids.writer(out, writer);
    out.count(counter);
  }
};

const readCounters = (reader: Reader, ids: Writers): (readonly [Writer, number])[] => {
  const out: (readonly [Writer, number])[] = [];
  for (let at = reader.count(); at > 0; at--) {
    const writer = ids.readWriter(reader);
    out.push([writer, Codec.number(reader, "a counter")]);
  }
  return out;
};

const past = (held: readonly number[], counter: number): number => {
  let [low, high] = [0, held.length];
  while (low < high) {
    const middle = (low + high) >>> 1;
    if ((held[middle] ?? 0) <= counter) low = middle + 1;
    else high = middle;
  }
  return low;
};

/** {@link Filter} */
export class Seen {
  constructor(
    public through: readonly number[] | undefined,
    public own: Dot,
    readonly unknown: readonly number[],
    readonly low: number,
  ) {}

  static all(): Seen {
    return new Seen(undefined, NOBODY, [], NONE);
  }

  get whole(): boolean {
    return this.through === undefined;
  }

  knows(dot: Dot): boolean {
    if (
      (dot.writer === this.own.writer && dot.counter === this.own.counter) ||
      this.through === undefined
    )
      return true;
    const known = this.through[dot.writer];
    return known !== undefined && dot.counter <= known;
  }
}

export interface Lens {
  readonly slot: number;
  readonly seen: Seen;
}

export interface Scope {
  readonly rows: Rows;
  readonly lenses: readonly Lens[];
  readonly work: Work;
}

export class Rows {
  readonly #writers: Writer[] = [];
  readonly #slots = new Map<string, number>();
  readonly #metas: Meta[] = [];
  readonly #sown = new Map<number, readonly [number, boolean]>();
  readonly #minted: { writer: number; counter: number } = { writer: NONE, counter: 0 };
  readonly #counters: number[][] = [];
  /** Beside each writer's counters, the row each names, or `NONE` for one only the floor names. */
  readonly #held: number[][] = [];
  readonly #spent = new Map<string, readonly [Writer, number]>();
  readonly #answered = new Map<string, number>();
  readonly #free: number[] = [];
  #floor = new Frontier();
  #ground = 0;

  /** {@link Seed} */
  encode(out: Bytes, ids: Writers, stamped: boolean): void {
    const frontier = this.frontier();
    writeCounters(out, ids, frontier.entries);
    const spent = [...this.#spent.values()]
      .filter(([writer, counter]) => counter > frontier.get(writer))
      .sort(([a], [b]) => (a.hex < b.hex ? -1 : a.hex > b.hex ? 1 : 0));
    writeCounters(out, ids, spent);
    if (!stamped) return;
    let stamp = this.#ground;
    for (const held of this.#held)
      for (const row of held) if (row !== NONE) stamp = Math.max(stamp, this.meta(row).stamp);
    out.count(stamp);
  }

  static decode(reader: Reader, ids: Writers, stamped: boolean): Rows {
    const rows = new Rows();
    const writer = rows.slot(new Writer(new Uint8Array(WRITER)));
    const floor = readCounters(reader, ids);
    for (const [named, counter] of floor) {
      const slot = rows.slot(named);
      (rows.#counters[slot] ?? missing()).push(counter);
      (rows.#held[slot] ?? missing()).push(NONE);
    }
    for (const [named, counter] of readCounters(reader, ids)) rows.spend(named, counter);
    if (stamped) rows.#ground = Codec.number(reader, "a stamp");
    rows.#metas.push({ writer, counter: 0, stamp: rows.#ground, sum: 0, pending: false });
    rows.#floor = new Frontier(floor);
    return rows;
  }

  /** {@link Seed} */
  seed(writer: Writer, counter: number, stamp: number): number {
    this.#metas.push({ writer: this.slot(writer), counter, stamp, sum: 0, pending: false });
    return this.#metas.length - 1;
  }

  /** {@link Seed} */
  sow(writer: Writer, counter: number, sown: readonly [number, boolean]): number {
    const row = this.seed(writer, counter, 0);
    this.#sown.set(row, sown);
    return row;
  }

  /** The dot holds until the next call, so a caller reads it before minting again. */
  minted(row: number, node: number): Dot {
    const meta = this.meta(row);
    const sown = this.#sown.get(row);
    if (sown === undefined) return meta;
    const [base, rise] = sown;
    this.#minted.writer = meta.writer;
    this.#minted.counter = meta.counter + (rise ? node - base : base - node);
    return this.#minted;
  }

  owned(own: number): Dot {
    return own === NONE ? NOBODY : this.meta(own);
  }

  floored(writer: Writer, counter: number): boolean {
    return counter <= this.#floor.get(writer);
  }

  below(frontier: Frontier, own: Writer | undefined): boolean {
    return this.#floor.entries.some(
      ([writer, counter]) => writer.hex !== own?.hex && frontier.get(writer) < counter,
    );
  }

  sunk(stamp: number): boolean {
    return stamp <= this.#ground;
  }

  meta(row: number): Meta {
    return this.#metas[row] ?? missing();
  }

  known(writer: Writer): number | undefined {
    return this.#slots.get(writer.hex);
  }

  slot(writer: Writer): number {
    const held = this.#slots.get(writer.hex);
    if (held !== undefined) return held;
    const slot = this.#writers.length;
    this.#writers.push(writer);
    this.#slots.set(writer.hex, slot);
    this.#counters.push([]);
    this.#held.push([]);
    return slot;
  }

  find(writer: Writer, counter: number): number | undefined {
    const slot = this.#slots.get(writer.hex);
    return slot === undefined ? undefined : this.#row(slot, counter);
  }

  #row(slot: number, counter: number): number | undefined {
    const held = this.#counters[slot] ?? [];
    const at = past(held, counter) - 1;
    const row = held[at] === counter ? this.#held[slot]?.[at] : undefined;
    return row === NONE ? undefined : row;
  }

  highest(writer: Writer): number {
    const slot = this.#slots.get(writer.hex);
    const held = slot === undefined ? undefined : this.#counters[slot]?.at(-1);
    return Math.max(held ?? 0, this.#spent.get(writer.hex)?.[1] ?? 0);
  }

  spend(writer: Writer, counter: number): void {
    this.#spent.set(writer.hex, [writer, Math.max(this.#spent.get(writer.hex)?.[1] ?? 0, counter)]);
  }

  /** {@link Withheld} */
  answered(writer: Writer): number {
    return Math.max(
      this.#spent.get(writer.hex)?.[1] ?? 0,
      this.#answered.get(writer.hex) ?? 0,
      this.#floor.get(writer),
    );
  }

  /** {@link Withheld} */
  answer(frontier: Frontier): void {
    for (const [writer, counter] of frontier.entries)
      this.#answered.set(writer.hex, Math.max(this.#answered.get(writer.hex) ?? 0, counter));
  }

  add(writer: Writer, counter: number, stamp: number): number {
    const slot = this.slot(writer);
    const meta = { writer: slot, counter, stamp, sum: 0, pending: false };
    const freed = this.#free.pop();
    const row = freed ?? this.#metas.length;
    this.#metas[row] = meta;
    const held = this.#counters[slot] ?? missing();
    const at = past(held, counter);
    held.splice(at, 0, counter);
    (this.#held[slot] ?? missing()).splice(at, 0, row);
    return row;
  }

  forget(row: number): void {
    const meta = this.meta(row);
    const held = this.#counters[meta.writer] ?? missing();
    const at = past(held, meta.counter) - 1;
    if (held[at] === meta.counter) {
      held.splice(at, 1);
      (this.#held[meta.writer] ?? missing()).splice(at, 1);
    }
    this.#free.push(row);
  }

  /** {@link Purged} */
  covered(row: number, floor: Frontier): boolean {
    const meta = this.meta(row);
    return !meta.pending && meta.counter <= floor.get(this.writer(row));
  }

  get slots(): readonly [number, number] {
    return [this.#metas.length, this.#metas.length - this.#free.length];
  }

  frontier(): Frontier {
    const known: (readonly [Writer, number])[] = [];
    for (const [slot, writer] of this.#writers.entries()) {
      const last = this.#counters[slot]?.at(-1);
      if (last !== undefined) known.push([writer, last]);
    }
    return new Frontier(known);
  }

  restamp(row: number, stamp: number): void {
    this.meta(row).stamp = stamp;
  }

  writer(row: number): Writer {
    return this.#writers[this.meta(row).writer] ?? missing();
  }

  named(slot: number): Writer {
    return this.#writers[slot] ?? missing();
  }

  key(row: number, index: number): Order {
    const meta = this.meta(row);
    return [meta.stamp, this.writer(row).hex, meta.counter, index];
  }

  through(frontier: Frontier): number[] {
    return this.#writers.map((writer) => frontier.get(writer));
  }

  lens(slot: number): Lens {
    const through = this.#counters.map((held) => held.at(-1) ?? 0);
    return { slot, seen: new Seen(through, NOBODY, [], NONE) };
  }

  moved(
    old: readonly number[],
    next: readonly number[],
    entering: number[],
    leaving: number[],
  ): void {
    for (const [slot, held] of this.#counters.entries()) {
      const [from, to] = [old[slot] ?? 0, next[slot] ?? 0];
      if (from === to) continue;
      const [low, high, into] = from < to ? [from, to, entering] : [to, from, leaving];
      const rows = this.#held[slot] ?? [];
      for (let at = past(held, low); at < held.length && (held[at] ?? 0) <= high; at++) {
        const row = rows[at];
        if (row !== undefined && row !== NONE) into.push(row);
      }
    }
  }

  names(frontier: Frontier, own: Dot, dot: Dot): boolean {
    return (
      (dot.writer === own.writer && dot.counter === own.counter) ||
      frontier.get(this.named(dot.writer)) >= dot.counter
    );
  }

  namesAll(frontier: Frontier, own: number): boolean {
    for (const [slot, held] of this.#counters.entries()) {
      const writer = this.#writers[slot];
      if (writer === undefined) continue;
      const at = past(held, frontier.get(writer));
      if (at === held.length) continue;
      const row = this.#held[slot]?.[at];
      if (at < held.length - 1 || row === NONE || row !== own) return false;
    }
    return true;
  }

  dot(row: number): readonly [Writer, number] {
    return [this.writer(row), this.meta(row).counter];
  }

  order(a: number, at: number, b: number, bt: number): number {
    const [left, right] = [this.meta(a), this.meta(b)];
    if (left.stamp !== right.stamp) return left.stamp < right.stamp ? -1 : 1;
    const [one, other] = [this.writer(a).hex, this.writer(b).hex];
    if (one !== other) return one < other ? -1 : 1;
    if (left.counter !== right.counter) return left.counter < right.counter ? -1 : 1;
    return at === bt ? 0 : at < bt ? -1 : 1;
  }

  /** The rows held that `seen` does not name, its own row excepted. */
  unknown(seen: Seen): number[] {
    const { through, own } = seen;
    if (through === undefined) return [];
    const out: number[] = [];
    for (const [slot, held] of this.#counters.entries()) {
      const rows = this.#held[slot] ?? [];
      for (let at = past(held, through[slot] ?? 0); at < held.length; at++) {
        const row = rows[at];
        if (row === undefined || row === NONE) continue;
        const meta = this.meta(row);
        if (meta.writer !== own.writer || meta.counter !== own.counter) out.push(row);
      }
    }
    return out;
  }

  knows(frontier: Frontier, own: number): Seen {
    return new Seen(
      this.#writers.map((writer) => frontier.get(writer)),
      this.owned(own),
      [],
      NONE,
    );
  }

  /** {@link Filter} */
  seen(frontier: Frontier | undefined, own: number): Seen {
    if (frontier === undefined) return Seen.all();
    const through = this.#writers.map((writer) => frontier.get(writer));
    const unknown: number[] = [];
    let low = NONE;
    for (const [slot, held] of this.#counters.entries()) {
      const rows = this.#held[slot] ?? [];
      for (let at = past(held, through[slot] ?? 0); at < held.length; at++) {
        const row = rows[at];
        if (row === undefined || row === NONE || row === own) continue;
        if (low === NONE || this.order(row, 0, low, 0) < 0) low = row;
        unknown.push(row);
      }
    }
    return new Seen(unknown.length === 0 ? undefined : through, this.owned(own), unknown, low);
  }
}

export const compareOrder = (a: Order, b: Order): number => {
  if (a[0] !== b[0]) return a[0] < b[0] ? -1 : 1;
  if (a[1] !== b[1]) return a[1] < b[1] ? -1 : 1;
  if (a[2] !== b[2]) return a[2] < b[2] ? -1 : 1;
  return a[3] === b[3] ? 0 : a[3] < b[3] ? -1 : 1;
};
