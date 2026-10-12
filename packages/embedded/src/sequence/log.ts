/**
 * A field's log: every event's operation as authored, positional, in the version its parents
 * name, beside the causal graph. Consecutive events of one edit are one run: an insertion's
 * elements at consecutive positions, or deletions at one position (forward) or at falling ones
 * (backspace). A deletion keeps what it removed, so a version's content can be rendered from a
 * later one. `Log` holds them in memory, the `Source` the race and the deployment read.
 * `crates/sequence/src/log.rs` is the same log.
 */
import { Graph } from "./graph";
import { History } from "./history";
import type { Source } from "./source";

export type Edit<C> =
  | { readonly kind: "insert"; readonly pos: number; readonly content: readonly C[] }
  | {
      readonly kind: "delete";
      readonly pos: number;
      readonly len: number;
      readonly forward: boolean;
      readonly content: readonly C[];
    };

export const editLength = <C>(edit: Edit<C>): number =>
  edit.kind === "insert" ? edit.content.length : edit.len;

/** An edit's events: `start` and the ones after it, one an element. */
export interface Run<C> {
  readonly start: number;
  readonly edit: Edit<C>;
}

export class Log<C> implements Source<C> {
  readonly graph = new Graph();
  readonly history = new History(this.graph);
  readonly #runs: Run<C>[] = [];
  /** Each run's author, for a log ranked by author before sequence. */
  #authors: number[] | undefined;

  /** Append `edit` as events standing on `parents`; answers the first event's version. */
  push(parents: readonly number[], edit: Edit<C>): number {
    const start = this.graph.add(editLength(edit), parents);
    this.#runs.push({ start, edit });
    return start;
  }

  /**
   * Append `edit` by `author`, in a log ranked by author before sequence: how a peer-to-peer
   * event graph (a trace recorded under Diamond Types) breaks ties, where the sequenced log breaks
   * them by sequence alone.
   */
  pushBy(author: number, parents: readonly number[], edit: Edit<C>): number {
    this.#authors ??= this.#runs.map(() => 0);
    this.#authors.push(author);
    return this.push(parents, edit);
  }

  #at(version: number): number {
    const runs = this.#runs;
    let low = 0;
    let high = runs.length;
    while (low < high) {
      const middle = (low + high) >> 1;
      const run = runs[middle] as Run<C>;
      if (run.start + editLength(run.edit) <= version) low = middle + 1;
      else high = middle;
    }
    return Math.min(low, runs.length - 1);
  }

  get entries(): Graph {
    return this.graph;
  }

  ranksBefore(a: number, b: number): boolean {
    const authors = this.#authors;
    if (authors !== undefined) {
      const first = authors[this.#at(a)] ?? 0;
      const second = authors[this.#at(b)] ?? 0;
      if (first !== second) return first < second;
    }
    return a < b;
  }

  run(version: number): Run<C> {
    return this.#runs[this.#at(version)] as Run<C>;
  }
}
