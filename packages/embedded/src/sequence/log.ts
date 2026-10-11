/**
 * A field's log: every event's operation as authored, positional, in the version its parents
 * name, beside the causal graph. Consecutive events of one edit are one run: an insertion's
 * elements at consecutive positions, or deletions at one position (forward) or at falling ones
 * (backspace). A deletion keeps what it removed, so a version's content can be rendered from a
 * later one. `crates/walker/src/log.rs` is the same log.
 */
import { Graph } from "./graph";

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

export interface Run<C> {
  readonly start: number;
  readonly edit: Edit<C>;
}

export class Log<C> {
  readonly graph = new Graph();
  readonly runs: Run<C>[] = [];
  /** Each run's author, for a log ranked by author before sequence. */
  #authors: number[] | undefined;

  /** Append `edit` as events standing on `parents`; answers the first event's version. */
  push(parents: readonly number[], edit: Edit<C>): number {
    const start = this.graph.add(editLength(edit), parents);
    this.runs.push({ start, edit });
    return start;
  }

  /**
   * Append `edit` by `author`, in a log ranked by author before sequence: how a peer-to-peer
   * event graph (a trace recorded under Diamond Types) breaks ties, where the sequenced log breaks
   * them by sequence alone.
   */
  pushBy(author: number, parents: readonly number[], edit: Edit<C>): number {
    this.#authors ??= this.runs.map(() => 0);
    this.#authors.push(author);
    return this.push(parents, edit);
  }

  #at(version: number): number {
    const runs = this.runs;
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

  /** Whether event `a` ranks before event `b` among concurrent insertions in one gap. */
  ranksBefore(a: number, b: number): boolean {
    const authors = this.#authors;
    if (authors !== undefined) {
      const first = authors[this.#at(a)] ?? 0;
      const second = authors[this.#at(b)] ?? 0;
      if (first !== second) return first < second;
    }
    return a < b;
  }

  /** The run holding event `version`. */
  run(version: number): Run<C> {
    return this.runs[this.#at(version)] as Run<C>;
  }

  /** The element event `version` inserted, when it is an insertion. */
  inserted(version: number): C | undefined {
    const run = this.run(version);
    return run.edit.kind === "insert" ? run.edit.content[version - run.start] : undefined;
  }

  /** The element event `version` deleted, when it is a deletion that kept it. */
  deleted(version: number): C | undefined {
    const run = this.run(version);
    return run.edit.kind === "delete" ? run.edit.content[version - run.start] : undefined;
  }

  /** Each run's piece inside `start..end`: the run, and the offsets it covers. */
  pieces(start: number, end: number, visit: (run: Run<C>, from: number, to: number) => void): void {
    let at = start;
    while (at < end) {
      const run = this.run(at);
      const stop = Math.min(run.start + editLength(run.edit), end);
      visit(run, at - run.start, stop - run.start);
      at = stop;
    }
  }
}
