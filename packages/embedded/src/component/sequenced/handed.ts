import { Row } from "../../sequence/fold/row";
import { Bytes } from "./bytes";
import { Routes } from "./route";
import { Tail, type Tailed } from "./tail";
import { View } from "./view";
import type { Absorbed, Delta } from "../../../../../docs/spec/fields/log.yaml";

type Listed = Tailed["rows"][number];

interface Dot {
  readonly writer: string;
  readonly counter: number;
  readonly slots: readonly string[];
}

/** {@link Delta}: the tail a push holds, which each call's answer raises and never replaces. */
export class Handed {
  readonly #rows = new Map<string, Tailed["rows"][number]>();
  readonly #lists = new Map<string, NonNullable<Tailed["lists"]>[number]>();
  readonly #ids = new Map<string, NonNullable<Tailed["ids"]>[number]>();
  readonly #absorbed = new Map<string, NonNullable<Tailed["absorbed"]>[number]>();
  readonly #dots = new Map<string, Dot | undefined>();
  readonly #covered = new View();
  readonly #fixed = new View();
  readonly #shown = new View();
  #digest: string | undefined;
  #opened: bigint | undefined;

  constructor(private readonly base?: Tailed) {
    if (base === undefined) return;
    this.#raise(base);
    for (const absorbed of base.absorbed ?? []) this.#absorbed.set(absorbed.slot, absorbed);
  }

  #raise({ covered, fixed, shown, digest, opened }: Tailed): void {
    for (const [view, bytes] of [
      [this.#covered, covered],
      [this.#fixed, fixed],
      [this.#shown, shown],
    ] as const)
      for (const [writer, counter] of View.decode(bytes).held) view.raise(writer, counter);
    if (digest !== undefined) this.#digest = digest;
    if (opened !== undefined && (this.#opened === undefined || opened > this.#opened))
      this.#opened = opened;
  }

  merge(delta: Tailed): this {
    this.#raise(delta);
    for (const row of delta.rows) this.#rows.set(Tail.key(row), row);
    for (const listed of delta.lists ?? []) this.#lists.set(listed.slot, listed);
    for (const keyed of delta.ids ?? []) this.#ids.set(keyed.id, keyed);
    for (const absorbed of delta.absorbed ?? []) this.#absorbed.set(absorbed.slot, absorbed);
    return this;
  }

  /** {@link Absorbed}: the rows past what every slot they write absorbs. */
  #kept(rows: readonly Listed[]): Listed[] {
    if (this.#absorbed.size === 0) return [...rows];
    const bounds = new Map(
      [...this.#absorbed.values()].map(
        ({ slot, after, through }) => [slot, [View.decode(after), View.decode(through)]] as const,
      ),
    );
    return rows.filter((listed) => {
      const dot = this.#dot(listed);
      return (
        dot === undefined ||
        !dot.slots.every((slot) => {
          const held = bounds.get(slot);
          return (
            held !== undefined &&
            dot.counter > held[0].get(dot.writer) &&
            dot.counter <= held[1].get(dot.writer)
          );
        })
      );
    });
  }

  #dot(listed: Listed): Dot | undefined {
    const key = Tail.key(listed);
    if (this.#dots.has(key)) return this.#dots.get(key);
    const row = Row.decode(Bytes.of(listed.row));
    const dot =
      listed.refused === true || row.ops.length === 0
        ? undefined
        : {
            writer: row.writer.hex,
            counter: row.counter,
            slots: row.ops.map(({ path }) => Routes.slot(path)),
          };
    this.#dots.set(key, dot);
    return dot;
  }

  /** {@link Delta} */
  static #over<Entry>(
    this: void,
    base: readonly Entry[] | undefined,
    key: (entry: Entry) => string,
    merged: ReadonlyMap<string, Entry>,
  ): Entry[] {
    if (base === undefined || base.length === 0) return [...merged.values()];
    const out = new Map(base.map((entry) => [key(entry), entry]));
    for (const [at, entry] of merged) out.set(at, entry);
    return [...out.values()];
  }

  get wire(): Tailed {
    return {
      covered: this.#covered.bytes,
      fixed: this.#fixed.bytes,
      shown: this.#shown.bytes,
      ...(this.#digest === undefined ? {} : { digest: this.#digest }),
      ...(this.#opened === undefined ? {} : { opened: this.#opened }),
      rows: this.#kept(Handed.#over(this.base?.rows, Tail.key, this.#rows)),
      lists: Handed.#over(this.base?.lists, ({ slot }) => slot, this.#lists),
      ids: Handed.#over(this.base?.ids, ({ id }) => id, this.#ids),
      ...(this.#absorbed.size === 0 ? {} : { absorbed: [...this.#absorbed.values()] }),
    };
  }
}
