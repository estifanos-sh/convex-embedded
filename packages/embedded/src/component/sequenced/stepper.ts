import { Fragment, type Mark } from "./fragment";
import { View } from "./view";
import type { Edges, Settled } from "../../../../../docs/spec/fields/log.yaml";

class Sums {
  #tree: number[];

  constructor(size: number) {
    this.#tree = Array.from({ length: size + 1 }, () => 0);
  }

  add(at: number, by: number): void {
    for (let index = at + 1; index < this.#tree.length; index += index & -index)
      this.#tree[index] = (this.#tree[index] ?? 0) + by;
  }

  below(at: number): number {
    let sum = 0;
    for (let index = at; index > 0; index -= index & -index) sum += this.#tree[index] ?? 0;
    return sum;
  }
}

interface Marked {
  readonly writer: string;
  readonly marks: Mark[];
  readonly best: Mark[];
}

/** {@link Edges}, {@link Settled} */
export class Stepper {
  readonly #dots = new Map<string, (readonly [dot: number, at: number, mark: boolean])[]>();
  readonly #marked = new Map<number, Marked[]>();
  #width: number[] = [];
  #widths = new Sums(0);
  #unit: number[] = [];
  #units = new Sums(0);
  #shown = new Sums(0);
  #view = new View();

  constructor(
    private readonly fragment: Fragment,
    view: View,
  ) {
    for (const [at, run] of fragment.runs.entries()) {
      this.#dot(run.writer, run.counter, run.rise, run.len, at, false);
      for (const { writer, counter, rise } of run.deleters)
        this.#dot(writer, counter, rise, run.len, at, false);
      for (const { writer, counter } of run.marks) this.#dot(writer, counter, 0, 1, at, true);
    }
    for (const held of this.#dots.values()) held.sort((a, b) => a[0] - b[0]);
    this.#reflect(view);
  }

  #dot(
    writer: string,
    counter: number,
    rise: number,
    len: number,
    at: number,
    mark: boolean,
  ): void {
    const held = this.#dots.get(writer) ?? [];
    for (let index = 0; index < (rise === 0 ? 1 : len); index++)
      held.push([counter + rise * index, at, mark]);
    this.#dots.set(writer, held);
  }

  #reflect(view: View): void {
    const { runs } = this.fragment;
    this.#width = runs.map((run) => Fragment.width(run, view.knows));
    this.#unit = runs.map((run) => Fragment.units(run, view.knows));
    this.#widths = new Sums(runs.length);
    this.#units = new Sums(runs.length);
    this.#shown = new Sums(runs.length);
    for (const [at, width] of this.#width.entries()) {
      this.#widths.add(at, width);
      this.#units.add(at, this.#unit[at] ?? 0);
      this.#shown.add(at, width > 0 ? 1 : 0);
    }
    this.#view = view.copy;
  }

  #touched(
    writer: string,
    low: number,
    high: number,
    into: Set<number>,
    marked: Set<number>,
  ): void {
    const held = this.#dots.get(writer);
    if (held === undefined) return;
    let first = 0;
    let last = held.length;
    while (first < last) {
      const middle = (first + last) >>> 1;
      if ((held[middle]?.[0] ?? 0) <= low) first = middle + 1;
      else last = middle;
    }
    for (let index = first; index < held.length; index++) {
      const entry = held[index];
      if (entry === undefined || entry[0] > high) break;
      into.add(entry[1]);
      if (entry[2]) marked.add(entry[1]);
    }
  }

  step(
    before: View,
    after: View,
  ): {
    spans: (readonly [from: number, to: number, rank: number, unit: number])[];
    scalars: number;
    units: number;
  } {
    const { runs } = this.fragment;
    if (!this.#view.same(before)) this.#reflect(before);
    const touched = new Set<number>();
    const marked = new Set<number>();
    for (const [writer, low, high] of [...after.past(before), ...before.past(after)])
      this.#touched(writer, low, high, touched, marked);
    const changed = [...touched]
      .filter((at) => {
        const run = runs[at];
        return run !== undefined && Fragment.moved(run, before.knows, after.knows, marked.has(at));
      })
      .sort((a, b) => a - b);
    const spans: (readonly [number, number, number, number])[] = [];
    let open: readonly [number, number, number] | undefined;
    let last = -1;
    for (const at of changed) {
      if (open !== undefined && this.#shown.below(at) > this.#shown.below(last + 1)) {
        spans.push([open[0], last + 1, open[1], open[2]]);
        open = undefined;
      }
      open ??= [at, this.#widths.below(at), this.#units.below(at)];
      last = at;
    }
    if (open !== undefined) spans.push([open[0], last + 1, open[1], open[2]]);
    const scalars = this.#widths.below(runs.length);
    const units = this.#units.below(runs.length);
    for (const at of touched) {
      const run = runs[at];
      const unit = run === undefined ? 0 : Fragment.units(run, after.knows);
      this.#units.add(at, unit - (this.#unit[at] ?? 0));
      this.#unit[at] = unit;
      const was = this.#width[at] ?? 0;
      const now = run === undefined ? 0 : Fragment.width(run, after.knows);
      if (now === was) continue;
      this.#width[at] = now;
      this.#widths.add(at, now - was);
      this.#shown.add(at, (now > 0 ? 1 : 0) - (was > 0 ? 1 : 0));
    }
    this.#view = after.copy;
    return { spans, scalars, units };
  }

  marks(view: View): (at: number) => Mark[] {
    return (at) =>
      this.#groups(at).flatMap(({ writer, marks, best }) => {
        const frontier = view.get(writer);
        let first = 0;
        let last = marks.length;
        while (first < last) {
          const middle = (first + last) >>> 1;
          if ((marks[middle]?.counter ?? 0) <= frontier) first = middle + 1;
          else last = middle;
        }
        const winner = best[first - 1];
        return winner === undefined ? [] : [winner];
      });
  }

  #groups(at: number): Marked[] {
    const held = this.#marked.get(at);
    if (held !== undefined) return held;
    const groups = new Map<string, Marked>();
    for (const mark of this.fragment.runs[at]?.marks ?? []) {
      const name = JSON.stringify([mark.key, mark.writer]);
      const group = groups.get(name) ?? { writer: mark.writer, marks: [], best: [] };
      group.marks.push(mark);
      groups.set(name, group);
    }
    const built = [...groups.values()];
    for (const { marks, best } of built) {
      marks.sort((a, b) => a.counter - b.counter || a.index - b.index);
      for (const [index, mark] of marks.entries()) {
        const before = best[index - 1];
        best.push(before !== undefined && Fragment.order(before, mark) > 0 ? before : mark);
      }
    }
    this.#marked.set(at, built);
    return built;
  }
}
