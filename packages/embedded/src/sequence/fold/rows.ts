/** `crates/sequence/src/fold/rows.rs` is the same. */ import { EmbeddedInvariantError } from "../../lib/error";
import type { Writer } from "../id";
import type { Frontier } from "./row";
import type { Filter, Pending } from "../../../../../docs/spec/fields/merge.yaml";

export const NONE = 0xffff_ffff;

/** {@link Pending} */
export const PENDING = Number.MAX_SAFE_INTEGER;

interface Meta {
  readonly writer: number;
  readonly counter: number;
  stamp: number;
}

const missing = (): never => {
  throw new EmbeddedInvariantError("a fold's row it does not hold");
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
    readonly through: readonly number[] | undefined,
    readonly own: number,
  ) {}

  static all(): Seen {
    return new Seen(undefined, NONE);
  }

  get whole(): boolean {
    return this.through === undefined;
  }

  knows(rows: Rows, row: number): boolean {
    if (row === this.own || this.through === undefined) return true;
    const meta = rows.meta(row);
    const known = this.through[meta.writer];
    return known !== undefined && meta.counter <= known;
  }
}

export class Rows {
  readonly #writers: Writer[] = [];
  readonly #slots = new Map<string, number>();
  readonly #metas: Meta[] = [];
  readonly #dots = new Map<string, number>();
  readonly #counters: number[][] = [];
  readonly #spent = new Map<string, number>();

  meta(row: number): Meta {
    return this.#metas[row] ?? missing();
  }

  #slot(writer: Writer): number {
    const held = this.#slots.get(writer.hex);
    if (held !== undefined) return held;
    const slot = this.#writers.length;
    this.#writers.push(writer);
    this.#slots.set(writer.hex, slot);
    this.#counters.push([]);
    return slot;
  }

  find(writer: Writer, counter: number): number | undefined {
    const slot = this.#slots.get(writer.hex);
    return slot === undefined ? undefined : this.#dots.get(`${slot}:${counter}`);
  }

  highest(writer: Writer): number {
    const slot = this.#slots.get(writer.hex);
    const held = slot === undefined ? undefined : this.#counters[slot]?.at(-1);
    return Math.max(held ?? 0, this.#spent.get(writer.hex) ?? 0);
  }

  spend(writer: Writer, counter: number): void {
    this.#spent.set(writer.hex, Math.max(this.#spent.get(writer.hex) ?? 0, counter));
  }

  add(writer: Writer, counter: number, stamp: number): number {
    const slot = this.#slot(writer);
    const row = this.#metas.length;
    this.#metas.push({ writer: slot, counter, stamp });
    this.#dots.set(`${slot}:${counter}`, row);
    const held = this.#counters[slot] ?? missing();
    held.splice(past(held, counter), 0, counter);
    return row;
  }

  forget(row: number): void {
    const meta = this.meta(row);
    this.#dots.delete(`${meta.writer}:${meta.counter}`);
    const held = this.#counters[meta.writer] ?? missing();
    const at = past(held, meta.counter) - 1;
    if (held[at] === meta.counter) held.splice(at, 1);
    if (row + 1 === this.#metas.length) this.#metas.pop();
  }

  restamp(row: number, stamp: number): void {
    this.meta(row).stamp = stamp;
  }

  writer(row: number): Writer {
    return this.#writers[this.meta(row).writer] ?? missing();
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

  /** {@link Filter}: a frontier that knows every row held filters nothing. */
  seen(frontier: Frontier | undefined, own: number): Seen {
    if (frontier === undefined) return new Seen(undefined, own);
    const through = this.#writers.map((writer) => frontier.get(writer));
    const mine = this.#metas[own];
    const whole = this.#counters.every((held, slot) => {
      const known = through[slot] ?? 0;
      for (let at = past(held, known); at < held.length; at++)
        if (mine === undefined || mine.writer !== slot || mine.counter !== held[at]) return false;
      return true;
    });
    return new Seen(whole ? undefined : through, own);
  }
}
