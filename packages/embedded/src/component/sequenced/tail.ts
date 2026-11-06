import { type Infer, v } from "convex/values";

import { Row } from "../../sequence/fold/row";
import { Bytes } from "./bytes";
import { Log, type Logged } from "./log";
import { View } from "./view";
import type { Adopted, Tail as TailLaw } from "../../../../../docs/spec/fields/log.yaml";

const listedValidator = v.object({ row: v.bytes(), ts: v.int64(), seq: v.number() });
export type Listed = Infer<typeof listedValidator>;

export const tailValidator = v.object({
  covered: v.bytes(),
  fixed: v.bytes(),
  shown: v.bytes(),
  digest: v.optional(v.string()),
  rows: v.array(
    v.object({
      row: v.bytes(),
      ts: v.int64(),
      seq: v.number(),
      refused: v.optional(v.literal(true)),
    }),
  ),
  lists: v.optional(v.array(v.object({ slot: v.string(), rows: v.array(listedValidator) }))),
});
export type Tailed = Infer<typeof tailValidator>;

/** {@link TailLaw} */
export class Tail {
  readonly #rows = new Map<string, Map<number, Logged>>();
  readonly lists: Map<string, readonly Listed[]>;
  readonly #covered: View;
  readonly #fixed: View;
  readonly #shown: View;
  #digest: string | undefined;

  constructor(
    covered = new View(),
    fixed = new View(),
    rows: Iterable<Logged> = [],
    shown = new View(),
    digest?: string,
    lists: Iterable<readonly [string, readonly Listed[]]> = [],
  ) {
    this.lists = new Map(lists);
    this.#covered = covered;
    this.#fixed = fixed;
    this.#shown = shown;
    this.#digest = digest;
    for (const logged of rows) this.#hold(logged);
  }

  #hold(logged: Logged): void {
    const writer = logged.row.writer.hex;
    const held = this.#rows.get(writer) ?? new Map<number, Logged>();
    held.set(logged.row.counter, logged);
    this.#rows.set(writer, held);
  }

  get #all(): Logged[] {
    return [...this.#rows.values()].flatMap((held) => [...held.values()]);
  }

  static decode(this: void, wire: Tailed | undefined): Tail {
    if (wire === undefined) return new Tail();
    return new Tail(
      View.decode(wire.covered),
      View.decode(wire.fixed),
      wire.rows.map(({ row, ts, seq, refused }) => ({
        row: Row.decode(Bytes.of(row)),
        ts,
        seq,
        refused: refused === true,
      })),
      View.decode(wire.shown),
      wire.digest,
      (wire.lists ?? []).map(({ slot, rows }) => [slot, rows] as const),
    );
  }

  get wire(): Tailed {
    return {
      covered: this.#covered.bytes,
      fixed: this.#fixed.bytes,
      shown: this.#shown.bytes,
      ...(this.#digest === undefined ? {} : { digest: this.#digest }),
      rows: this.#all.map(({ row, ts, seq, refused }) => ({
        row: Bytes.buffer(row.encode()),
        ts,
        seq,
        ...(refused ? { refused: true as const } : {}),
      })),
      lists: [...this.lists].map(([slot, rows]) => ({ slot, rows: [...rows] })),
    };
  }

  get own(): Tailed {
    return new Tail(
      new View(),
      new View(),
      this.#all.filter(({ ts }) => ts === Log.OWN),
    ).wire;
  }

  get rows(): Row[] {
    return this.#all.map(({ row }) => row);
  }

  get shown(): View {
    return this.#shown;
  }

  /** {@link Adopted} */
  get digest(): string | undefined {
    return this.#digest;
  }

  /** {@link Adopted} */
  rendered(digest: string): void {
    this.#digest = digest;
  }

  async take(
    ranges: readonly (readonly [string, number, number])[],
    entered: boolean,
    shown: View,
    read: (ranges: readonly (readonly [string, number, number])[]) => Promise<Logged[]>,
  ): Promise<Logged[]> {
    const bound = entered ? this.#fixed : this.#covered;
    const missing = ranges.flatMap(([writer, low, high]) => {
      const from = Math.max(low, Math.min(bound.get(writer), high));
      return from < high ? [[writer, from, high, from === low] as const] : [];
    });
    const reading = missing.map(([writer, from, high]) => [writer, from, high] as const);
    for (const logged of reading.length === 0 ? [] : await read(reading)) this.#hold(logged);
    for (const [writer, from, high, whole] of missing) {
      if (whole || this.#fixed.get(writer) >= from)
        this.#fixed.raise(writer, entered ? high : Math.min(high, shown.get(writer)));
      this.#covered.raise(writer, high);
    }
    return ranges
      .flatMap(([writer, low, high]) =>
        [...(this.#rows.get(writer)?.values() ?? [])].filter(
          ({ row }) => row.counter > low && row.counter <= high,
        ),
      )
      .sort((a, b) => Log.order(a, b));
  }

  /** {@link TailLaw} */
  async enter(
    read: (ranges: readonly (readonly [string, number, number])[]) => Promise<Logged[]>,
  ): Promise<void> {
    const ranges = this.#covered.past(this.#fixed);
    if (ranges.length === 0) return;
    for (const logged of await read(ranges)) this.#hold(logged);
    for (const [writer, , high] of ranges) this.#fixed.raise(writer, high);
  }

  logged(row: Row, seq: number, refused = false, shown = false): void {
    this.#hold({ ...Log.own(row, seq), refused });
    const { hex } = row.writer;
    if (shown) this.#shown.raise(hex, row.counter);
    if (this.#covered.get(hex) === row.counter - 1) this.#covered.raise(hex, row.counter);
    if (this.#fixed.get(hex) === row.counter - 1) this.#fixed.raise(hex, row.counter);
  }
}
