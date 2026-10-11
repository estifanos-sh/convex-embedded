/**
 * A document at a version: what a replica holds, and what a replay's output is applied to.
 * `crates/walker/src/branch.rs` is the same branch.
 */
import { Chunks } from "./chunks";
import type { Edit } from "./log";
import { Events, type Source } from "./source";
import { type Out, Walker } from "./walker";

/**
 * A document's content at `version`, and the replay its merges continue: every event the branch
 * holds past the replay's base, placed, so a merge replays only the events it brings. The replay
 * is dropped where the branch's version is one event, a critical version among the events it
 * holds; an event standing behind the replay's base rebuilds it from the common version.
 */
export class Branch<C> {
  #walker: Walker | undefined;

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
  merge(source: Source<C>, version: readonly number[]): Out<C>[] {
    const log = new Events(source);
    let outs: Out<C>[] = [];
    let walker = this.#walker ?? new Walker(this.version, this.content.length);
    this.#walker = undefined;
    if (!walker.advance(log, this.version, version, outs)) {
      outs = [];
      walker = Walker.build(log, this.version, { branch: this.content.length }, version, outs);
    }
    this.version = log.history.dominators([...this.version, ...version]);
    this.apply(outs);
    if (this.version.length > 1) this.#walker = walker;
    return outs;
  }

  /**
   * The document at the log's every event, replayed from nothing. Wherever every event so far is
   * behind one and every later event stands on it (a critical version, Eg-walker §3.5), the
   * replay's state is dropped, and events each standing on the one before apply directly: only
   * events concurrent with others build items.
   */
  static checkout<C>(source: Source<C>, outs: Out<C>[]): Branch<C> {
    const log = new Events(source);
    const entries = [...log.history.all()];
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
