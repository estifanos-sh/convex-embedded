/**
 * Eg-walker's replay (Gentle & Kleppmann, *Collaborative Text Editing with Eg-walker*, EuroSys
 * 2025, §3.2–3.6) with FugueMax placement (Weidner, Gentle & Kleppmann, *The Art of the Fugue*,
 * Def. 4 and §IV) and the log sequence as the tie-break, on runs of items. It follows
 * `josephg/eg-walker-reference` (`src/index.ts`, BSD-2-Clause) item for item. Siblings under one
 * left origin and right parent are indexed by rank, so an insertion into a gap many concurrent
 * insertions share starts its scan past the last that ranks before it, never at the first.
 * `crates/walker/src/walker.rs` is the same walker: the device runs that one, the deployment
 * this, and `tool bench --race merge` holds them to one output.
 */
import { Side } from "./history";
import type { Run } from "./log";
import { Siblings } from "./siblings";
import { Events, type Source } from "./source";
import { INSERTED, leftAt, NONE, NOT_YET, PLACEHOLDER, Tree } from "./tree";

/** One operation of the end version's content: what a replay emits. */
export type Out<C> =
  | { readonly kind: "insert"; readonly pos: number; readonly content: readonly C[] }
  | { readonly kind: "delete"; readonly pos: number; readonly len: number };

/**
 * What a replay learns its placeholder's length from: the branch's content, whose length a first
 * replay compares the placeholder's excess against, or the content at the common version itself,
 * as the sequenced log stores each prefix's length. `root` names a log whose every event stands
 * past one placeholder of that length: the replay starts from it and replays every event, with no
 * walk back to find a common version (one writer's branch, as protocol v19 §4.4 reads it).
 */
export type Length =
  | { readonly branch: number }
  | { readonly common: number }
  | { readonly root: number };

/** The items a run of deletion events deleted: from `target` up when `forward`, else down. */
interface Target {
  readonly start: number;
  readonly len: number;
  readonly target: number;
  readonly forward: boolean;
}

/** Push `start..end` onto a list of ranges visited from the highest down. */
function pushReversed(list: [number, number][], start: number, end: number): void {
  const last = list.at(-1);
  if (last !== undefined && last[0] === end) last[0] = start;
  else list.push([start, end]);
}

export class Walker {
  readonly tree: Tree;
  /**
   * Each placed insertion that does not continue the event before it, by left origin and right
   * parent: siblings under one pair stand in the order in rank order, since each was placed among
   * the others by rank and every one was concurrent with the next.
   */
  readonly #siblings = new Map<number, Map<number, Siblings>>();
  /** Each deletion run applied, by its first event, ascending. */
  readonly #targets: Target[] = [];

  /** A replay standing at `version`, over content of at most `len` elements there. */
  constructor(
    private version: readonly number[],
    len: number,
  ) {
    this.tree = Tree.placeholder(len);
  }

  /**
   * Where item `version` stands at the end version: the items visible there before it, and
   * whether it is one of them. A mark's window maps through it to the content it merges into.
   */
  place(version: number): readonly [number, boolean] | undefined {
    const at = this.tree.find(version);
    return at === undefined ? undefined : [this.tree.before("end", at), !this.tree.span(at).end];
  }

  #target(target: Target): void {
    const targets = this.#targets;
    let low = 0;
    let high = targets.length;
    while (low < high) {
      const middle = (low + high) >> 1;
      if ((targets[middle] as Target).start < target.start) low = middle + 1;
      else high = middle;
    }
    if (targets[low]?.start === target.start) targets[low] = target;
    else targets.splice(low, 0, target);
  }

  /** The item ranges the deletion events `start..end` deleted. */
  #deleted(start: number, end: number): [number, number][] {
    const targets = this.#targets;
    let low = 0;
    let high = targets.length;
    while (low < high) {
      const middle = (low + high) >> 1;
      if ((targets[middle] as Target).start <= start) low = middle + 1;
      else high = middle;
    }
    const out: [number, number][] = [];
    for (let at = Math.max(0, low - 1); at < targets.length; at++) {
      const target = targets[at] as Target;
      if (target.start >= end) break;
      const lo = Math.max(start, target.start);
      const hi = Math.min(end, target.start + target.len);
      if (lo >= hi) continue;
      const offset = lo - target.start;
      const len = hi - lo;
      out.push(
        target.forward ? [target.target + offset, len] : [target.target - offset - len + 1, len],
      );
    }
    return out;
  }

  #shift<C>(log: Events<C>, start: number, end: number, delta: number): void {
    const pieces: [number, number, boolean][] = [];
    log.pieces(start, end, (run, from, to) =>
      pieces.push([run.start + from, run.start + to, run.edit.kind === "insert"]),
    );
    if (delta < 0) pieces.reverse();
    for (const [from, to, insert] of pieces) {
      if (insert) this.tree.modify(from, to - from, (span) => (span.cur += delta));
      else
        for (const [target, len] of this.#deleted(from, to))
          this.tree.modify(target, len, (span) => (span.cur += delta));
    }
  }

  #apply<C>(log: Events<C>, start: number, end: number, out: Out<C>[] | undefined): void {
    const pieces: [number, number, number][] = [];
    log.pieces(start, end, (run, from, to) => pieces.push([run.start, from, to]));
    for (const [runStart, from, to] of pieces) {
      const edit = log.run(runStart).edit;
      if (edit.kind === "insert") {
        const pos = this.#insert(log, runStart + from, edit.pos + from, to - from);
        out?.push({ kind: "insert", pos, content: edit.content.slice(from, to) });
      } else {
        const low = edit.forward ? edit.pos : edit.pos - (to - 1);
        this.#delete(runStart, edit.pos, edit.forward, from, low, to - from, out);
      }
    }
  }

  /** Place `len` items from `id` at `pos` of the current version; answers their end place. */
  #insert<C>(log: Events<C>, id: number, pos: number, len: number): number {
    const tree = this.tree;
    let cursor = tree.start();
    let left = NONE;
    if (pos > 0) {
      const before = tree.locate("cur", pos - 1) ?? tree.start();
      cursor = tree.after(before);
      left = tree.span(before).id + before.at;
    }
    const known = tree.before("known", cursor);
    let right = NONE;
    if (known < tree.count("known")) {
      const at = tree.locate("known", known);
      if (at !== undefined) right = tree.span(at).id + at.at;
    }
    let end = tree.before("end", cursor);
    let dest = cursor;
    const first = tree.item(cursor);
    if (first !== undefined && tree.span(first).cur === NOT_YET) {
      const leftRank = tree.rank(left);
      const rightRank = tree.rankRight(right);
      let scan = cursor;
      let scanEnd = end;
      // Every item from the cursor to the last sibling ranking before the new item is in the left
      // origin's subtree and concurrent with it, so the scan passes them without stopping, and
      // nothing it carries survives passing a sibling: it resumes past it.
      const sibling = this.#sibling(log, id, left, right);
      const at = sibling === undefined ? undefined : tree.find(sibling);
      if (at !== undefined) {
        scan = tree.past(at);
        scanEnd = tree.before("end", scan);
        dest = scan;
        end = scanEnd;
      }
      let scanning = false;
      for (;;) {
        const other = tree.item(scan);
        if (other === undefined) break;
        const span = tree.span(other);
        if (span.cur !== NOT_YET) break;
        // An origin shared with the new item has its rank: no walk up the tree. Concurrent
        // insertions into one gap all share both, so a scan past them costs a comparison each.
        const origin = leftAt(span, other.at);
        const otherLeft = origin === left ? leftRank : tree.rank(origin);
        if (otherLeft < leftRank) break;
        if (otherLeft === leftRank) {
          const otherRight = span.right === right ? rightRank : tree.rankRight(span.right);
          if (otherRight === rightRank && log.ranksBefore(id, span.id + other.at)) break;
          scanning = otherRight < rightRank;
        }
        if (!span.end) scanEnd += span.len - other.at;
        scan = tree.past(other);
        if (!scanning) {
          dest = scan;
          end = scanEnd;
        }
      }
    }
    if (left === NONE || left + 1 !== id) {
      let byRight = this.#siblings.get(left);
      if (byRight === undefined) this.#siblings.set(left, (byRight = new Map()));
      let siblings = byRight.get(right);
      if (siblings === undefined) byRight.set(right, (siblings = new Siblings()));
      siblings.add(log, id);
    }
    tree.insert(dest, { id, len, left, right, cur: INSERTED, end: false });
    return end;
  }

  /**
   * The last sibling under `left` and `right` ranking before `id`: a listed insertion, or the item
   * after `left` in its run, which has `left` as its left origin without being listed.
   */
  #sibling<C>(log: Events<C>, id: number, left: number, right: number): number | undefined {
    const listed = this.#siblings.get(left)?.get(right)?.floor(log, id);
    if (left === NONE) return listed;
    const next = left + 1;
    const at = this.tree.find(next);
    if (at === undefined) return listed;
    const span = this.tree.span(at);
    if (leftAt(span, at.at) !== left || span.right !== right || !log.ranksBefore(next, id))
      return listed;
    return listed === undefined || log.ranksBefore(listed, next) ? next : listed;
  }

  /** Delete `len` items at current positions `low..low + len`, events `from..` of a run. */
  #delete<C>(
    runStart: number,
    pos: number,
    forward: boolean,
    from: number,
    low: number,
    len: number,
    out: Out<C>[] | undefined,
  ): void {
    const tree = this.tree;
    let done = 0;
    while (done < len) {
      const at = tree.locate("cur", low);
      if (at === undefined) return;
      const span = tree.span(at);
      const taken = Math.min(len - done, span.len - at.at);
      const first = span.id + at.at;
      if (!span.end) out?.push({ kind: "delete", pos: tree.before("end", at), len: taken });
      tree.modify(first, taken, (held) => {
        held.cur = 1;
        held.end = true;
      });
      if (forward)
        this.#target({ start: runStart + from + done, len: taken, target: first, forward: true });
      else {
        const highest = low + done + taken - 1;
        this.#target({
          start: runStart + (pos - highest),
          len: taken,
          target: first + taken - 1,
          forward: false,
        });
      }
      done += taken;
    }
  }

  /** Whether the replay placed or applied event `version`: what it can retreat. */
  #holds<C>(run: Run<C>, version: number): boolean {
    return run.edit.kind === "insert"
      ? this.tree.find(version) !== undefined
      : this.#deleted(version, version + 1).length > 0;
  }

  /**
   * Walk events `start..end` in log order: move to each piece's parents, then apply it. Answers
   * false, stopping before the piece, when a piece stands behind the version the replay began
   * at: an event it would retreat is one it never placed. Within a piece of the log, each event
   * stands on the one before, so the lowest tells.
   */
  traverse<C>(log: Events<C>, start: number, end: number, out: Out<C>[] | undefined): boolean {
    const pieces: [number, number, readonly number[]][] = [];
    log.history.pieces(start, end, (from, to, parents) => pieces.push([from, to, parents]));
    for (const [from, to, parents] of pieces) {
      const { onlyA, onlyB } = log.history.diff(this.version, parents);
      let held = true;
      for (const [lo, hi] of onlyA)
        log.pieces(lo, hi, (run, low) => {
          held &&= this.#holds(run, run.start + low);
        });
      if (!held) return false;
      for (let at = onlyA.length - 1; at >= 0; at--) {
        const [lo, hi] = onlyA[at] as [number, number];
        this.#shift(log, lo, hi, -1);
      }
      for (const [lo, hi] of onlyB) this.#shift(log, lo, hi, 1);
      this.#apply(log, from, to, out);
      this.version = [to - 1];
    }
    return true;
  }

  /**
   * Walk the events of `ranges` without emitting, in a topological order that follows each chain
   * to its end before turning to another: after a piece, the piece standing on its last event
   * alone goes next, else the lowest piece left. Any topological order reaches the same state
   * (Eg-walker §3.2); this one retreats and advances a writer's work once per switch, where log
   * order would at every interleaved record.
   */
  #replay<C>(log: Events<C>, ranges: readonly [number, number][]): void {
    const pieces: [number, number][] = [];
    const children = new Map<number, number[]>();
    for (const [start, end] of ranges)
      log.history.pieces(start, end, (from, to, parents) => {
        if (parents.length === 1) {
          const parent = parents[0] as number;
          const list = children.get(parent);
          if (list === undefined) children.set(parent, [pieces.length]);
          else list.push(pieces.length);
        }
        pieces.push([from, to]);
      });
    const done = pieces.map(() => false);
    let lowest = 0;
    let current: number | undefined;
    for (let step = 0; step < pieces.length; step++) {
      let pick =
        current === undefined
          ? undefined
          : children
              .get((pieces[current] as [number, number])[1] - 1)
              ?.find((child) => !done[child]);
      if (pick === undefined) {
        while (done[lowest]) lowest++;
        pick = lowest;
      }
      const [from, to] = pieces[pick] as [number, number];
      this.traverse(log, from, to, undefined);
      done[pick] = true;
      current = pick;
    }
  }

  /**
   * A replay of `ranges`, every event `branch` holds past the common version `common`, standing on
   * a placeholder exactly as long as the content at `common`. That length is what the replay
   * learns: a first replay over a placeholder of an upper bound (an event per element) shows the
   * bound's excess past `shown`, the content at `branch`, and a second replays over the exact one.
   * A placeholder past the content is not inert: an insertion at the end takes it as right parent,
   * and FugueMax then orders it otherwise than at the true end.
   */
  static #stand<C>(
    log: Events<C>,
    common: readonly number[],
    ranges: readonly [number, number][],
    branch: readonly number[],
    length: Length,
  ): Walker {
    if ("common" in length || "root" in length) {
      const walker = new Walker(common, "common" in length ? length.common : length.root);
      walker.#replay(log, ranges);
      return walker;
    }
    const shown = length.branch;
    const bound = common.length === 0 || branch.length === 0 ? 0 : Math.max(...branch) + 1;
    const walker = new Walker(common, bound);
    walker.#replay(log, ranges);
    const extra = Math.max(0, walker.tree.count("end") - shown);
    if (extra === 0) return walker;
    const exact = new Walker(common, bound - extra);
    exact.#replay(log, ranges);
    return exact;
  }

  /**
   * Merge the events of `merge` a branch at `branch` lacks into it, its placeholder's length
   * learned from `length`, as `build` does. Answers the merged version.
   */
  static merge<C>(
    source: Source<C>,
    branch: readonly number[],
    length: Length,
    merge: readonly number[],
    out: Out<C>[],
  ): number[] {
    const log = new Events(source);
    Walker.build(log, branch, length, merge, out);
    return log.history.dominators([...branch, ...merge]);
  }

  /**
   * Continue this replay, which holds every event a branch at `branch` holds past its base, with
   * the events of `merge` the branch lacks, emitting each transformed to the branch's content: the
   * cost of the events it brings and of what they retreat and advance, never of the history behind
   * them. Answers false when one stands behind the replay's base; the replay is then spent, and
   * `out` holds part of the merge.
   */
  advance<C>(
    log: Events<C>,
    branch: readonly number[],
    merge: readonly number[],
    out: Out<C>[],
  ): boolean {
    const { onlyB } = log.history.diff(branch, merge);
    return onlyB.every(([start, end]) => this.traverse(log, start, end, out));
  }

  /**
   * The replay of a merge of `merge` into a branch at `branch`, its placeholder's length learned
   * from `length`: replay from their common version, with a placeholder for the content there, the
   * events only the branch holds (and those both hold) without emitting, then the new ones,
   * emitting each transformed to the branch's content.
   */
  static build<C>(
    log: Events<C>,
    branch: readonly number[],
    length: Length,
    merge: readonly number[],
    out: Out<C>[],
  ): Walker {
    let fresh: [number, number][] = [];
    let conflicts: [number, number][] = [];
    let common: readonly number[] = [];
    if ("root" in length) {
      fresh = log.history.diff(branch, merge).onlyB;
      const first = fresh[0]?.[0] ?? log.history.next;
      conflicts = first > 0 ? [[0, first]] : [];
    } else {
      common = log.history.conflicting(branch, merge, (start, end, side) =>
        pushReversed(side === Side.B ? fresh : conflicts, start, end),
      );
      fresh.reverse();
      conflicts.reverse();
    }
    const walker = Walker.#stand(log, common, conflicts, branch, length);
    for (const [start, end] of fresh) walker.traverse(log, start, end, out);
    return walker;
  }

  /**
   * Render the content at `version`, an earlier version than `head` (whose content is `content`),
   * from the head: replay what `head` holds past their common version, step back to `version`,
   * and read each item visible there. An item placed before the replay began is read from the
   * head's content where the head still shows it, and from the deletion that removed it
   * otherwise. `undefined` when such a deletion kept no content.
   */
  static render<C>(
    source: Source<C>,
    head: readonly number[],
    content: readonly C[],
    length: Length,
    version: readonly number[],
  ): C[] | undefined {
    const log = new Events(source);
    let spans: [number, number][] = [];
    let common: readonly number[] = [];
    if ("root" in length) spans = log.history.next > 0 ? [[0, log.history.next]] : [];
    else {
      common = log.history.conflicting(head, version, (start, end) =>
        pushReversed(spans, start, end),
      );
      spans.reverse();
    }
    const walker = Walker.#stand(log, common, spans, head, length);
    const { onlyA, onlyB } = log.history.diff(walker.version, version);
    for (let at = onlyA.length - 1; at >= 0; at--) {
      const [lo, hi] = onlyA[at] as [number, number];
      walker.#shift(log, lo, hi, -1);
    }
    for (const [lo, hi] of onlyB) walker.#shift(log, lo, hi, 1);
    const removed = new Map<number, number>();
    for (const target of walker.#targets)
      for (let step = 0; step < target.len; step++) {
        const id = target.forward ? target.target + step : target.target - step;
        if (id >= PLACEHOLDER) removed.set(id, target.start + step);
      }
    const out: C[] = [];
    let end = 0;
    for (const span of walker.tree.spans())
      for (let step = 0; step < span.len; step++) {
        const id = span.id + step;
        if (span.cur === INSERTED) {
          let element: C | undefined;
          if (id < PLACEHOLDER) element = log.inserted(id);
          else if (span.end) {
            const deletion = removed.get(id);
            element = deletion === undefined ? undefined : log.deleted(deletion);
          } else element = content[end];
          if (element === undefined) return undefined;
          out.push(element);
        }
        if (!span.end) end++;
      }
    return out;
  }
}
