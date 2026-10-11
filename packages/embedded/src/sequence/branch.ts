/**
 * A document at a version: what a replica holds, and what a replay's output is applied to.
 * `crates/walker/src/branch.rs` is the same branch.
 */
import { Chunks } from "./chunks";
import type { Edit, Log } from "./log";
import { type Out, Walker } from "./walker";

export class Branch<C> {
  constructor(
    readonly content: Chunks<C> = new Chunks(),
    public version: number[] = [],
  ) {}

  apply(outs: readonly Out<C>[]): void {
    for (const out of outs)
      if (out.kind === "insert") this.content.insert(out.pos, out.content);
      else this.content.remove(out.pos, out.len);
  }

  /** Merge every event of `version` this branch lacks; answers what changed, in order. */
  merge(log: Log<C>, version: readonly number[]): Out<C>[] {
    const outs: Out<C>[] = [];
    this.version = Walker.merge(log, this.version, { branch: this.content.length }, version, outs);
    this.apply(outs);
    return outs;
  }

  /**
   * The document at the log's every event, replayed from nothing. Wherever every event so far is
   * behind one and every later event stands on it (a critical version, Eg-walker §3.5), the
   * replay's state is dropped, and events each standing on the one before apply directly: only
   * events concurrent with others build items.
   */
  static checkout<C>(log: Log<C>, outs: Out<C>[]): Branch<C> {
    const entries = log.graph.entries;
    const least: number[] = Array.from({ length: entries.length }, () => Infinity);
    let running = Infinity;
    for (let at = entries.length - 1; at >= 0; at--) {
      least[at] = running;
      const parents = (entries[at] as (typeof entries)[number]).parents;
      running = Math.min(running, parents.length === 0 ? -1 : Math.min(...parents));
    }
    const branch = new Branch<C>();
    let walker: Walker | undefined;
    for (let at = 0; at < entries.length; at++) {
      const { start, end, parents } = entries[at] as (typeof entries)[number];
      const last = end - 1;
      const before = branch.version;
      const rest = before.filter((head) => !parents.includes(head));
      const sequential = rest.length === 0;
      branch.version = [...rest, last].sort((a, b) => a - b);
      const critical = branch.version.length === 1 && (least[at] as number) >= last;
      const from = outs.length;
      if (sequential && critical) {
        log.pieces(start, end, (run, low, high) => outs.push(direct(run.edit, low, high)));
        branch.apply(outs.slice(from));
        walker = undefined;
        continue;
      }
      walker ??= new Walker(before, branch.content.length);
      walker.traverse(log, start, end, outs);
      branch.apply(outs.slice(from));
      if (critical) walker = undefined;
    }
    return branch;
  }
}

/** An event run's piece `from..to` as the operation it is, standing on the one before it. */
function direct<C>(edit: Edit<C>, from: number, to: number): Out<C> {
  return edit.kind === "insert"
    ? { kind: "insert", pos: edit.pos + from, content: edit.content.slice(from, to) }
    : { kind: "delete", pos: edit.forward ? edit.pos : edit.pos - (to - 1), len: to - from };
}
