import type { Value } from "convex/values";

import type { Cover } from "./covers";
import type { Run } from "./positions";
import type { Rows, Seen } from "./rows";
import type { Runs } from "./runs";
import type { Work } from "./work";
import type { Keyed, Marks } from "../../../../../docs/spec/fields/conflicts.yaml";
import type { Filter } from "../../../../../docs/spec/fields/merge.yaml";

/**
 * One mark op's key, value and the nodes it marks, held once however many it covers.
 *
 * {@link Marks}
 */
export interface Mark {
  readonly dot: Cover;
  readonly key: string;
  readonly value: Value | undefined;
  readonly nodes: Runs;
}

type Piece = readonly [number, number, number];

const lexical = (a: readonly number[], b: readonly number[]): number => {
  for (let at = 0; at < a.length; at++) {
    const [left, right] = [a[at] ?? 0, b[at] ?? 0];
    if (left !== right) return left - right;
  }
  return 0;
};

/**
 * The marks over each node a walk of a text meets, per key in register order ({@link Keyed}), and
 * the keys whose marks changed since it last asked: a walk costs the runs its marks hold and the
 * nodes it meets, never a node times its marks.
 */
export class Over {
  readonly #marks: Mark[];
  readonly #keys = new Map<string, number[]>();
  #dirty: string[] = [];

  constructor(
    private readonly rows: Rows,
    marks: Iterable<Mark>,
  ) {
    this.#marks = [...marks];
  }

  /** Walks `spans`, a text's runs of handles in order, calling `visit` at each node until it answers false. */
  walk(spans: readonly Run[], visit: (over: Over, node: number, shown: boolean) => boolean): void {
    const pieces = this.#pieces(spans);
    for (const [at, span] of spans.entries()) {
      const held = pieces[at] ?? [];
      const ends = held.map(([, to, mark]) => [to, mark]).sort(lexical);
      let [entered, left] = [0, 0];
      for (let offset = 0; offset < span.len; offset++) {
        for (let end = ends[left]; end !== undefined && end[0] === offset; end = ends[++left])
          this.#leave(end[1] ?? 0);
        for (
          let piece = held[entered];
          piece !== undefined && piece[0] === offset;
          piece = held[++entered]
        )
          this.#enter(piece[2]);
        if (!visit(this, span.first + offset, span.shown)) return;
      }
      for (const [, mark] of ends.slice(left)) this.#leave(mark ?? 0);
    }
  }

  /** Each span's marks as `[from, to, mark]` offsets into it, one sweep of the spans and the marks' runs in handle order. */
  #pieces(spans: readonly Run[]): Piece[][] {
    const runs: Piece[] = [];
    for (const [at, mark] of this.#marks.entries())
      for (const [first, length] of mark.nodes.runs) runs.push([first, first + length, at]);
    if (runs.length === 0) return [];
    runs.sort(lexical);
    const order = spans
      .map((_, at) => at)
      .sort((a, b) => (spans[a]?.first ?? 0) - (spans[b]?.first ?? 0));
    const out: Piece[][] = spans.map(() => []);
    let open: Piece[] = [];
    let next = 0;
    for (const at of order) {
      const span = spans[at];
      const pieces = out[at];
      if (span === undefined || pieces === undefined) continue;
      const [first, end] = [span.first, span.first + span.len];
      for (let run = runs[next]; run !== undefined && run[0] < end; run = runs[++next])
        open.push(run);
      open = open.filter(([, stop]) => stop > first);
      for (const [start, stop, mark] of open)
        pieces.push([Math.max(start, first) - first, Math.min(stop, end) - first, mark]);
      pieces.sort(lexical);
    }
    return out;
  }

  #enter(at: number): void {
    const mark = this.#marks[at];
    if (mark === undefined) return;
    let list = this.#keys.get(mark.key);
    if (list === undefined) {
      list = [];
      this.#keys.set(mark.key, list);
    }
    let [low, high] = [0, list.length];
    while (low < high) {
      const middle = (low + high) >>> 1;
      const other = this.#marks[list[middle] ?? 0]?.dot ?? mark.dot;
      if (this.rows.order(other[0], other[1], mark.dot[0], mark.dot[1]) < 0) low = middle + 1;
      else high = middle;
    }
    list.splice(low, 0, at);
    this.#dirty.push(mark.key);
  }

  #leave(at: number): void {
    const mark = this.#marks[at];
    if (mark === undefined) return;
    const list = this.#keys.get(mark.key);
    if (list !== undefined) {
      const index = list.indexOf(at);
      if (index >= 0) list.splice(index, 1);
      if (list.length === 0) this.#keys.delete(mark.key);
    }
    this.#dirty.push(mark.key);
  }

  /** The keys whose marks changed since the last call, each once. */
  changed(): string[] {
    const out = [...new Set(this.#dirty)];
    this.#dirty = [];
    return out;
  }

  /** The canonically latest mark over the node under `key`. */
  top(key: string): Mark | undefined {
    const list = this.#keys.get(key);
    const at = list?.at(-1);
    return at === undefined ? undefined : this.#marks[at];
  }

  /** The latest mark over the node under `key` that `seen` names. {@link Filter} */
  best(key: string, seen: Seen, work: Work): Mark | undefined {
    const list = this.#keys.get(key) ?? [];
    for (let at = list.length - 1; at >= 0; at--) {
      const mark = this.#marks[list[at] ?? 0];
      if (mark === undefined) continue;
      if (seen.whole || seen.knows(this.rows.meta(mark.dot[0]))) return mark;
      work.corrected += 1;
    }
    return undefined;
  }

  /** Every mark over the node. */
  get all(): Mark[] {
    const out: Mark[] = [];
    for (const list of this.#keys.values())
      for (const at of list) {
        const mark = this.#marks[at];
        if (mark !== undefined) out.push(mark);
      }
    return out;
  }
}
