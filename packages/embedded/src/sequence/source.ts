/**
 * Where a walker reads a field's events: the causal graph's entries and each run's operation, by
 * version. `Log` holds them in memory; a device reads them from its store, so only a replay's
 * transient state is resident. `crates/sequence/src/source.rs` is the same source.
 */
import { type Entries, History } from "./history";
import { editLength, type Run } from "./log";

export interface Source<C> {
  /** The causal graph's entries. */
  readonly entries: Entries;
  /** The run holding event `version`. */
  run(version: number): Run<C>;
  /**
   * Whether event `a` ranks before event `b` among concurrent insertions in one gap: by sequence,
   * after author when the log is ranked by author. It is one total order over the field's events
   * on every replica: an event not yet sequenced ranks after every sequenced one, and a source may
   * change an event's rank as it learns its place, but never the order of two events, or the
   * merge depends on the order it learned them in.
   */
  ranksBefore(a: number, b: number): boolean;
}

/** A source's events as a walker reads them. */
export class Events<C> {
  readonly history: History;

  constructor(readonly source: Source<C>) {
    this.history = new History(source.entries);
  }

  run(version: number): Run<C> {
    return this.source.run(version);
  }

  ranksBefore(a: number, b: number): boolean {
    return this.source.ranksBefore(a, b);
  }

  /** Each run's piece inside `start..end`: the run, and the offsets it covers. */
  pieces(start: number, end: number, visit: (run: Run<C>, from: number, to: number) => void): void {
    let at = start;
    while (at < end) {
      const run = this.source.run(at);
      const stop = Math.min(run.start + editLength(run.edit), end);
      visit(run, at - run.start, stop - run.start);
      at = stop;
    }
  }

  /** The element event `version` inserted, when it is an insertion. */
  inserted(version: number): C | undefined {
    const run = this.source.run(version);
    return run.edit.kind === "insert" ? run.edit.content[version - run.start] : undefined;
  }

  /** The element event `version` deleted, when it is a deletion that kept it. */
  deleted(version: number): C | undefined {
    const run = this.source.run(version);
    return run.edit.kind === "delete" ? run.edit.content[version - run.start] : undefined;
  }
}
