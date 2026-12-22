import { Rows } from "../../lib/rows";
import { Cells } from "../../lib/cells";
import { type Infer, v } from "convex/values";

import { Hex } from "../../lib/digest";
import { LIMITS } from "../../lib/limits";
import { Row } from "../../sequence/fold/row";
import { Absorbed, absorbedValidator } from "./absorbed";
import { arrayBuffer } from "./bytes";
import { type Logged, OWN, logNamed, ownLogged, pastOrder } from "./log";
import { pathSlot } from "./route";
import { View } from "./view";
import type { Stored } from "./lists";
import type { Marks } from "./marks";
import type {
  Adopted,
  Hold,
  Settled,
  Shown,
  Snapshot,
} from "../../../../../docs/spec/fields/log.yaml";

const listedValidator = () => v.object({ row: v.bytes(), ts: v.int64(), seq: v.number() });
export type Listed = Infer<ReturnType<typeof listedValidator>>;

export const tailValidator = () =>
  v.object({
    covered: v.bytes(),
    fixed: v.bytes(),
    shown: v.bytes(),
    digest: v.optional(v.string()),
    opened: v.optional(v.int64()),
    rows: v.array(
      v.object({
        row: v.bytes(),
        ts: v.int64(),
        seq: v.number(),
        refused: v.optional(v.literal(true)),
      }),
    ),
    lists: v.optional(
      v.array(
        v.object({
          slot: v.string(),
          mark: v.string(),
          part: v.number(),
          rows: v.array(listedValidator()),
        }),
      ),
    ),
    ids: v.optional(v.array(v.object({ id: v.string(), key: v.optional(v.string()) }))),
    absorbed: v.optional(v.array(absorbedValidator())),
  });
export type Tailed = Infer<ReturnType<typeof tailValidator>>;

const at = ({ ts, seq }: { readonly ts: bigint; readonly seq: number }): string => `${ts}:${seq}`;

const encoded = ({ row, ts, seq, refused }: Logged): Tailed["rows"][number] => ({
  row: arrayBuffer(row.encode()),
  ts,
  seq,
  ...(refused ? { refused: true as const } : {}),
});

/** {@link Hold} */
export class Tail {
  readonly #rows = new Map<string, Map<number, Logged>>();
  readonly #counters = new Map<string, number[]>();
  readonly #added = new Map<string, Logged>();
  readonly #fresh = new Map<string, Logged>();
  readonly lists = new Cells<readonly Listed[]>();
  /** {@link Settled} */
  readonly keys: Map<string, string | undefined>;
  readonly #keyed: Set<string>;
  readonly absorbed: Map<string, Absorbed>;
  readonly #absorbs = new Set<string>();
  readonly seeds = new Rows<Promise<Stored>>();
  readonly marks = new Map<string, Marks>();
  readonly #given = new Map<string, boolean>();
  readonly #listed = new Cells();
  readonly #covered: View;
  readonly #fixed: View;
  readonly #shown: View;
  #digest: string | undefined;
  #opened: bigint | undefined;

  constructor(
    covered = new View(),
    fixed = new View(),
    rows: Iterable<Logged> = [],
    shown = new View(),
    digest?: string,
    lists: NonNullable<Tailed["lists"]> = [],
    opened?: bigint,
    keys: Iterable<readonly [string, string | undefined]> = [],
    absorbed: Iterable<Absorbed> = [],
  ) {
    this.#opened = opened;
    this.absorbed = new Map([...absorbed].map((held) => [held.slot, held]));
    for (const { slot, mark, part, rows } of lists) {
      this.lists.set(slot, mark, String(part), rows);
      this.#listed.add(slot, mark, String(part));
    }
    this.keys = new Map(keys);
    this.#keyed = new Set(this.keys.keys());
    this.#covered = covered;
    this.#fixed = fixed;
    this.#shown = shown;
    this.#digest = digest;
    for (const logged of rows) {
      this.#given.set(at(logged), logged.refused);
      this.#hold(logged);
    }
  }

  #hold(read: Logged): void {
    const writer = read.row.writer.hex;
    const held = this.#rows.get(writer) ?? new Map<number, Logged>();
    const own = held.get(read.row.counter);
    const logged =
      read.ts !== OWN && own?.ts === OWN && own.seq === read.seq && own.refused === read.refused
        ? own
        : read;
    if (!held.has(logged.row.counter)) {
      const counters = this.#counters.get(writer) ?? [];
      counters.splice(Tail.#after(counters, logged.row.counter), 0, logged.row.counter);
      this.#counters.set(writer, counters);
    }
    held.set(logged.row.counter, logged);
    this.#rows.set(writer, held);
    const id = `${writer}:${logged.row.counter}`;
    if (this.#given.get(at(logged)) === logged.refused) {
      this.#added.delete(id);
      this.#fresh.delete(id);
    } else {
      this.#added.set(id, logged);
      this.#fresh.set(id, logged);
    }
  }

  /** {@link Settled} */
  carried(slot: string, mark: string): readonly Listed[] | undefined {
    const rows: Listed[] = [];
    for (let part = 0; ; part += 1) {
      const held = this.lists.get(slot, mark, String(part));
      if (held === undefined) return part === 0 ? undefined : rows;
      rows.push(...held);
    }
  }

  carry(slot: string, mark: string, rows: readonly Listed[]): void {
    const width = LIMITS.arrayItems;
    for (let part = 0; part === 0 || part * width < rows.length; part += 1)
      this.lists.set(slot, mark, String(part), rows.slice(part * width, (part + 1) * width));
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
        row: Row.decode(new Uint8Array(row)),
        ts,
        seq,
        refused: refused === true,
      })),
      View.decode(wire.shown),
      wire.digest,
      wire.lists ?? [],
      wire.opened,
      (wire.ids ?? []).map(({ id, key }) => [id, key] as const),
      (wire.absorbed ?? []).map(Absorbed.decode),
    );
  }

  get #stated(): { digest?: string; opened?: bigint } {
    return {
      ...(this.#digest === undefined ? {} : { digest: this.#digest }),
      ...(this.#opened === undefined ? {} : { opened: this.#opened }),
    };
  }

  get wire(): Tailed {
    return {
      covered: this.#covered.bytes,
      fixed: this.#fixed.bytes,
      shown: this.#shown.bytes,
      ...this.#stated,
      rows: this.#all.map(encoded),
      lists: [...this.lists.entries()].map(([slot, mark, part, rows]) => ({
        slot,
        mark,
        part: Number(part),
        rows: [...rows],
      })),
      ids: Tail.#ids(this.keys),
      ...Tail.#absorbing(this.absorbed.values()),
    };
  }

  /** {@link Settled} */
  get delta(): Tailed {
    return this.#since(this.#added.values());
  }

  fresh(): Tailed {
    const rows = [...this.#fresh.values()];
    this.#fresh.clear();
    return this.#since(rows);
  }

  /** {@link Hold} */
  below(row: Row): Row[] {
    const writer = row.writer.hex;
    const counters = this.#counters.get(writer) ?? [];
    const counter = counters[Tail.#after(counters, row.counter - 1) - 1];
    const held = counter === undefined ? undefined : this.#rows.get(writer)?.get(counter);
    return held === undefined ? [] : [held.row];
  }

  static #after(this: void, counters: readonly number[], counter: number): number {
    let low = 0;
    let high = counters.length;
    while (low < high) {
      const middle = (low + high) >>> 1;
      if ((counters[middle] ?? 0) <= counter) low = middle + 1;
      else high = middle;
    }
    return low;
  }

  #since(added: Iterable<Logged>): Tailed {
    return {
      covered: this.#covered.bytes,
      fixed: this.#fixed.bytes,
      shown: this.#shown.bytes,
      ...this.#stated,
      rows: [...added].map(encoded),
      lists: [...this.lists.entries()]
        .filter(([slot, mark, part]) => !this.#listed.has(slot, mark, part))
        .map(([slot, mark, part, rows]) => ({ slot, mark, part: Number(part), rows: [...rows] })),
      ids: Tail.#ids([...this.keys].filter(([id]) => !this.#keyed.has(id))),
      ...Tail.#absorbing(
        [...this.#absorbs].flatMap((slot) => {
          const held = this.absorbed.get(slot);
          return held === undefined ? [] : [held];
        }),
      ),
    };
  }

  static #absorbing(this: void, absorbed: Iterable<Absorbed>): Pick<Tailed, "absorbed"> {
    const wire = [...absorbed].map((held) => held.wire);
    return wire.length === 0 ? {} : { absorbed: wire };
  }

  static #ids(
    this: void,
    keys: Iterable<readonly [string, string | undefined]>,
  ): NonNullable<Tailed["ids"]> {
    return [...keys].map(([id, key]) => (key === undefined ? { id } : { id, key }));
  }

  /** {@link Settled} */
  absorb(absorbed: Absorbed): void {
    this.absorbed.set(absorbed.slot, absorbed);
    this.#absorbs.add(absorbed.slot);
  }

  /** {@link Settled} */
  shed(): void {
    if (this.absorbed.size === 0) return;
    for (const [writer, held] of this.#rows)
      for (const [counter, { row, refused }] of held) {
        const slots = row.ops.map(({ path }) => pathSlot(path));
        if (
          refused ||
          slots.length === 0 ||
          !Absorbed.covers(this.absorbed, writer, counter, slots)
        )
          continue;
        held.delete(counter);
        const counters = this.#counters.get(writer) ?? [];
        counters.splice(Tail.#after(counters, counter) - 1, 1);
        this.#added.delete(`${writer}:${counter}`);
        this.#fresh.delete(`${writer}:${counter}`);
      }
  }

  static key(this: void, held: { readonly ts: bigint; readonly seq: number }): string {
    return at(held);
  }

  /** {@link Settled} */
  static slim(this: void, held: Tailed, writer: string): Tailed {
    const { covered, fixed, shown, digest, opened, rows } = held;
    const mine = Hex.decode(writer);
    let last: Tailed["rows"][number] | undefined;
    for (const candidate of rows) {
      const bytes = new Uint8Array(candidate.row);
      if (mine === undefined || mine.some((byte, index) => bytes[index] !== byte)) continue;
      if (last === undefined || pastOrder(last, candidate) < 0) last = candidate;
    }
    return {
      covered,
      fixed,
      shown,
      ...(digest === undefined ? {} : { digest }),
      ...(opened === undefined ? {} : { opened }),
      rows: last === undefined ? [] : [last],
    };
  }

  get held(): Logged[] {
    return this.#all;
  }

  get rows(): Row[] {
    return this.#all.map(({ row }) => row);
  }

  get shown(): View {
    return this.#shown;
  }

  get opened(): bigint | undefined {
    return this.#opened;
  }

  /** {@link Adopted} */
  get digest(): string | undefined {
    return this.#digest;
  }

  /** {@link Adopted} */
  rendered(digest: string): void {
    this.#digest = digest;
  }

  /** {@link Shown}, {@link Snapshot} */
  async open(
    state: View,
    fold: View,
    at: bigint | undefined,
    snapshot: bigint,
    read: (after: bigint | undefined) => Promise<Logged[]>,
  ): Promise<void> {
    const after = this.#opened;
    if (after !== undefined && after >= snapshot) return;
    this.#opened = snapshot;
    const held = after === undefined ? state.copy : state.union(this.#covered);
    const digest = this.#shows(await read(after), held, at);
    for (const [writer, counter] of state.union(fold).held) this.#shown.raise(writer, counter);
    this.#digest =
      digest ?? (at !== undefined && after !== undefined && at > after ? undefined : this.#digest);
  }

  #shows(rows: readonly Logged[], held: View, at: bigint | undefined): string | undefined {
    let digest: string | undefined;
    for (const logged of rows) {
      const { hex } = logged.row.writer;
      const { counter } = logged.row;
      this.#hold(logged);
      this.#shown.raise(hex, counter);
      digest = logNamed(logged, at) ?? digest;
      if (counter !== held.get(hex) + 1) continue;
      held.raise(hex, counter);
      this.#covered.raise(hex, counter);
      this.#fixed.raise(hex, counter);
    }
    return digest;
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
      .sort((a, b) => pastOrder(a, b));
  }

  /** {@link Hold} */
  async enter(
    read: (ranges: readonly (readonly [string, number, number])[]) => Promise<Logged[]>,
  ): Promise<void> {
    const ranges = this.#covered.past(this.#fixed);
    if (ranges.length === 0) return;
    for (const logged of await read(ranges)) this.#hold(logged);
    for (const [writer, , high] of ranges) this.#fixed.raise(writer, high);
  }

  logged(row: Row, seq: number, refused = false, shown = false): void {
    this.read({ ...ownLogged(row, seq), refused }, shown);
  }

  /** {@link Hold} */
  read(logged: Logged, shown = false): void {
    this.#hold(logged);
    const { writer, counter } = logged.row;
    if (shown) this.#shown.raise(writer.hex, counter);
    if (this.#covered.get(writer.hex) === counter - 1) this.#covered.raise(writer.hex, counter);
    if (this.#fixed.get(writer.hex) === counter - 1) this.#fixed.raise(writer.hex, counter);
  }
}
