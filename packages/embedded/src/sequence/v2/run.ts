/**
 * One order-tree entry: a run of key-consecutive placements with one parent and one placing entry.
 * Item `i` of a run is a child of item `i - 1`, so a run is a chain in the origin tree and its
 * items' depths rise by one. What few runs carry (a move's item, an override, a retraction,
 * own-authored-delete marks) is held apart and shared by a run's copies until one of them writes
 * it, so a page of runs stays small to copy along a write's path and a copy shares it.
 *
 * A run keeps no origins: an author's own items are known to every record of its writer, so its
 * resolved origins are never read, and every other branch derives them from the tree. What drop
 * rule 3 asks of them, whether a placement above the floor names a tombstone, is the `named`
 * watermark its placement raised. `crates/sequence/src/v2/run.rs` is the same.
 */
import { type Id, Writer } from "../id";
import { Tag, type Under } from "./tag";
import type { Purge } from "../../../../../docs/spec/fields/drops.yaml";

/** No marks, shared by every run that holds none. */
const NONE: readonly (readonly [Writer, number])[] = [];

export class Extra {
  /** With `under`: the floor of the record that placed the run, which its override stands on. */
  pin = 0;

  constructor(
    /** The item a move's placement places; absent when the placement is keyed by its item. */
    public item?: Id,
    public under?: Under,
    public retracted?: Tag,
    /** Per writer, the seq of a placed record of that writer that deleted the run (`authored`). */
    public authored: readonly (readonly [Writer, number])[] = NONE,
    /**
     * The writer whose branch placed the run as its own when its items are another writer's: a
     * Head written for that writer's record, minted under the record's Head writer.
     */
    public owner?: Writer,
    /** A list or tree placement's successor: the item's next placement, in placement order. */
    public next?: Id,
    /** On an item's first placement, once it has others: its newest placement. */
    public latest?: Id,
  ) {}

  get empty(): boolean {
    return (
      this.item === undefined &&
      this.under === undefined &&
      this.retracted === undefined &&
      this.authored.length === 0 &&
      this.owner === undefined &&
      this.next === undefined &&
      this.latest === undefined
    );
  }

  clone(): Extra {
    const out = new Extra(
      this.item,
      this.under,
      this.retracted,
      this.authored,
      this.owner,
      this.next,
      this.latest,
    );
    out.pin = this.pin;
    return out;
  }
}

export class Run {
  /**
   * Item `i` was placed by the entry `i` after the first's (one item an entry, as a writer types),
   * each at the first's op; otherwise every item was placed by the first's.
   */
  stride = false;
  /** The first entry that took the first item out. */
  deleted: Tag | undefined;
  /**
   * How each later item's delete seq steps from the one before (−1, 0 or 1), at the first's op: a
   * run deleted backwards or forwards a scalar an entry stays one run.
   */
  slope = 0;
  /** The head seq the drop that took the run out of every view was appended at. */
  dropped: number | undefined;
  /** The newest seq a placement made the run readable at ({@link Purge}). */
  named = 0;
  extra: Extra | undefined;
  /** Whether `extra` is shared with a copy, so a write copies it first. */
  #shared = false;

  constructor(
    public first: Id,
    public len: number,
    /**
     * The first item's parent in the shared tree: the visible item it was placed right after,
     * contracted onto a purged parent's parent.
     */
    public parent: Id | undefined,
    public depth: number,
    public placed: Tag,
  ) {}

  clone(): Run {
    const out = new Run(this.first, this.len, this.parent, this.depth, this.placed);
    out.stride = this.stride;
    out.deleted = this.deleted;
    out.slope = this.slope;
    out.dropped = this.dropped;
    out.named = this.named;
    out.extra = this.extra;
    if (this.extra !== undefined) {
      out.#shared = true;
      this.#shared = true;
    }
    return out;
  }

  get last(): Id {
    return this.first.add(this.len - 1);
  }

  /** The offset of `id` in the run. */
  offset(id: Id): number | undefined {
    if (!id.writer.equals(this.first.writer) || id.clock < this.first.clock) return undefined;
    const offset = id.clock - this.first.clock;
    return offset < this.len ? offset : undefined;
  }

  /** The tag that placed the item at `offset`. */
  tag(offset: number): Tag {
    return this.stride ? new Tag(this.placed.seq + offset, this.placed.op) : this.placed;
  }

  /** The first offset placed after `base`, when there is one. */
  after(base: number): number | undefined {
    if (this.placed.seq > base) return 0;
    if (this.stride && this.tag(this.len - 1).seq > base) return base + 1 - this.placed.seq;
    return undefined;
  }

  get writer(): Writer {
    return this.first.writer;
  }

  /** The writer whose own the run is: its owner's for a Head's items, else its items' writer. */
  get author(): Writer {
    return this.extra?.owner ?? this.first.writer;
  }

  get under(): Under | undefined {
    return this.extra?.under;
  }

  get retracted(): Tag | undefined {
    return this.extra?.retracted;
  }

  get authored(): readonly (readonly [Writer, number])[] {
    return this.extra?.authored ?? NONE;
  }

  get visible(): boolean {
    return this.deleted === undefined && this.retracted === undefined;
  }

  /** The held-apart fields to write: made when first written, copied while a copy shares them. */
  held(): Extra {
    if (this.extra === undefined) this.extra = new Extra();
    else if (this.#shared) this.extra = this.extra.clone();
    this.#shared = false;
    return this.extra;
  }

  /** Drop the held-apart fields once they hold nothing. */
  settle(): void {
    if (this.extra?.empty === true) this.extra = undefined;
  }

  /** The items from `at` on, as a run of their own; this run keeps those before. */
  split(at: number): Run {
    const tail = new Run(
      this.first.add(at),
      this.len - at,
      this.first.add(at - 1),
      this.depth + at,
      this.tag(at),
    );
    tail.stride = this.stride;
    tail.deleted = this.deletedAt(at);
    tail.slope = this.slope;
    tail.dropped = this.dropped;
    tail.named = this.named;
    const extra = this.extra;
    if (extra !== undefined) {
      tail.extra = new Extra(
        extra.item?.add(at),
        undefined,
        extra.retracted,
        extra.authored,
        extra.owner,
      );
      tail.settle();
    }
    this.len = at;
    return tail;
  }

  /** Whether `next`'s placements continue this run's: one entry placed both, or each item was the next entry's. */
  #continues(next: Run): boolean {
    if (!this.stride && !next.stride && next.placed.equals(this.placed)) return true;
    return (
      (this.stride || this.len === 1) &&
      (next.stride || next.len === 1) &&
      next.placed.op === this.placed.op &&
      next.placed.seq === this.placed.seq + this.len
    );
  }

  /** The tag that took the item at `offset` out. */
  deletedAt(offset: number): Tag | undefined {
    const tag = this.deleted;
    return tag === undefined
      ? undefined
      : new Tag(Math.max(tag.seq + this.slope * offset, 0), tag.op);
  }

  /** The newest seq that took an item out, 0 when none did. */
  /** The oldest seq that took any of its items out, by a delete or a retraction; none when none did. */
  get taken(): number | undefined {
    const deleted = this.deletedAt(this.slope > 0 ? 0 : this.len - 1)?.seq;
    const retracted = this.retracted?.seq;
    if (deleted !== undefined && retracted !== undefined) return Math.min(deleted, retracted);
    return deleted ?? retracted;
  }

  get removed(): number {
    const tag = this.deleted;
    return tag === undefined
      ? 0
      : Math.max(tag.seq + this.slope * (this.slope > 0 ? this.len - 1 : 0), 0);
  }

  /** The offsets `from..to` of the items taken out after `base`. */
  deletedAfter(base: number): readonly [number, number] | undefined {
    const tag = this.deleted;
    if (tag === undefined) return undefined;
    const count = (seq: number): number => Math.min(seq, this.len);
    if (this.slope === 0) return tag.seq > base ? [0, this.len] : undefined;
    if (this.slope === 1) {
      const from = count(Math.max(base + 1 - tag.seq, 0));
      return from < this.len ? [from, this.len] : undefined;
    }
    const to = count(Math.max(tag.seq - base, 0));
    return to > 0 ? [0, to] : undefined;
  }

  /**
   * The slope the deletes of this run and `next` share as one run, when they do: −1, 0 or 1, read
   * whole before it is kept, so no difference passes for one in range.
   */
  #sloped(next: Run): number | undefined {
    const first = this.deleted;
    const then = next.deleted;
    if (first === undefined || then === undefined)
      return first === undefined && then === undefined ? 0 : undefined;
    let slope: number;
    if (this.len > 1) slope = this.slope;
    else if (next.len > 1) slope = next.slope;
    else slope = then.seq - first.seq;
    if (slope < -1 || slope > 1) return undefined;
    const reach = first.seq + slope * this.len;
    return then.op === first.op &&
      then.seq === reach &&
      (next.len === 1 || next.slope === slope) &&
      (this.len === 1 || this.slope === slope)
      ? slope
      : undefined;
  }

  /**
   * The run `next` joined onto this one. Its `named` is the newer of the two: `named` only bounds
   * how long a drop or purge waits, so a joined run waits as long as either part.
   */
  absorb(next: Run): void {
    this.stride = this.stride || next.stride || !next.placed.equals(this.placed);
    const slope = this.#sloped(next);
    if (slope !== undefined) this.slope = slope;
    this.named = Math.max(this.named, next.named);
    this.len += next.len;
  }

  /** Whether `next`, right after this run in the order, continues it. */
  joins(next: Run): boolean {
    const end = this.first.clock + this.len;
    const parent = next.parent;
    return (
      next.first.clock === end &&
      parent !== undefined &&
      parent.clock === end - 1 &&
      next.first.writer.equals(this.first.writer) &&
      parent.writer.equals(this.first.writer) &&
      next.depth === this.depth + this.len &&
      this.#continues(next) &&
      this.#sloped(next) !== undefined &&
      next.dropped === this.dropped &&
      this.extra?.item === undefined &&
      this.extra?.next === undefined &&
      this.extra?.latest === undefined &&
      next.extra?.item === undefined &&
      next.extra?.under === undefined &&
      next.extra?.next === undefined &&
      next.extra?.latest === undefined &&
      same(next.retracted, this.retracted) &&
      sameAuthored(next.authored, this.authored) &&
      next.author.equals(this.author)
    );
  }
}

function same(a: Tag | undefined, b: Tag | undefined): boolean {
  return a === undefined ? b === undefined : a.equals(b);
}

function sameAuthored(
  a: readonly (readonly [Writer, number])[],
  b: readonly (readonly [Writer, number])[],
): boolean {
  if (a.length !== b.length) return false;
  for (let at = 0; at < a.length; at++) {
    const mine = a[at];
    const other = b[at];
    if (mine === undefined || other === undefined) return false;
    if (!mine[0].equals(other[0]) || mine[1] !== other[1]) return false;
  }
  return true;
}
