/**
 * What an order-tree node knows of its subtree (architecture v2 §3.1): counts and maxima that a
 * descent prunes by, and the lazy tags a range write leaves on the O(log n) nodes covering it. A
 * child's lazy tags live on its entry in its parent page, so pushing them one level down rewrites
 * only the page a path already rewrites. `crates/sequence/src/v2/summary.rs` is the same.
 */
import type { Reader } from "../../lib/reader";
import type { Writer as Bytes } from "../../lib/writer";
import { Codec } from "./codec";
import type { Run } from "./run";
import { Tag } from "./tag";

/** `u32::MAX`: the depth of an empty subtree. */
export const DEEPEST = 0xffff_ffff;

/** A subtree's annotations, with every lazy tag on its own entry and below applied. */
export class Summary {
  constructor(
    public total = 0,
    public visible = 0,
    public undropped = 0,
    /** The newest placement seq among the visible items, 0 when none. */
    public newest = 0,
    /** The least depth of a run's first item, `DEEPEST` when empty. */
    public depth = DEEPEST,
    /** The newest drop seq among the dropped items, 0 when none. */
    public dropped = 0,
    /** The newest seq that took an item out, 0 when none. */
    public removed = 0,
  ) {}

  static of(run: Run): Summary {
    const visible = run.visible;
    return new Summary(
      run.len,
      visible ? run.len : 0,
      run.dropped === undefined ? run.len : 0,
      visible ? run.tag(run.len - 1).seq : 0,
      run.depth,
      run.dropped ?? 0,
      run.deleted?.seq ?? 0,
    );
  }

  clone(): Summary {
    return new Summary(
      this.total,
      this.visible,
      this.undropped,
      this.newest,
      this.depth,
      this.dropped,
      this.removed,
    );
  }

  add(other: Summary): void {
    this.total += other.total;
    this.visible += other.visible;
    this.undropped += other.undropped;
    this.newest = Math.max(this.newest, other.newest);
    this.depth = Math.min(this.depth, other.depth);
    this.dropped = Math.max(this.dropped, other.dropped);
    this.removed = Math.max(this.removed, other.removed);
  }

  write(out: Bytes): void {
    out.count(this.total);
    out.count(this.visible);
    out.count(this.undropped);
    out.count(this.newest);
    out.u32(this.depth);
    out.count(this.dropped);
    out.count(this.removed);
  }

  static read(reader: Reader): Summary {
    const number = (): number => Codec.number(reader, "a summary count");
    const total = number();
    const visible = number();
    const undropped = number();
    const newest = number();
    const depth = reader.u32();
    const dropped = number();
    return new Summary(total, visible, undropped, newest, depth, dropped, number());
  }

  static sum(parts: Iterable<Summary>): Summary {
    const out = new Summary();
    for (const part of parts) out.add(part);
    return out;
  }

  /** The summary once `lazy` covers the subtree. */
  under(lazy: Lazy): Summary {
    const out = this.clone();
    if (lazy.delete !== undefined)
      out.removed =
        out.visible > 0 || (out.removed === 0 && out.total > 0)
          ? lazy.delete.seq
          : Math.min(out.removed, lazy.delete.seq);
    if (lazy.delete !== undefined || lazy.retract !== undefined) {
      out.visible = 0;
      out.newest = 0;
    }
    if (out.depth !== DEEPEST) out.depth = shifted(out.depth, lazy.shift);
    return out;
  }
}

function shifted(depth: number, shift: number): number {
  const out = depth + shift;
  return out < 0 || out > DEEPEST ? 0 : out;
}

/** Tags pending over a whole subtree. */
export class Lazy {
  /**
   * A delete covering the subtree; combined by the oldest, which is the one that took each covered
   * item out.
   */
  delete: Tag | undefined;
  /** A retraction covering the subtree; combined by the newest (FIX 1). */
  retract: Tag | undefined;
  named: number;
  shift: number;

  constructor(deleted?: Tag, retract?: Tag, named = 0, shift = 0) {
    this.delete = deleted;
    this.retract = retract;
    this.named = named;
    this.shift = shift;
  }

  clone(): Lazy {
    return new Lazy(this.delete, this.retract, this.named, this.shift);
  }

  get empty(): boolean {
    return (
      this.delete === undefined &&
      this.retract === undefined &&
      this.named === 0 &&
      this.shift === 0
    );
  }

  /** Whether it takes every item it covers out of view. */
  get hides(): boolean {
    return this.delete !== undefined || this.retract !== undefined;
  }

  write(out: Bytes): void {
    Codec.option(out, this.delete, (held) => held.write(out));
    Codec.option(out, this.retract, (held) => held.write(out));
    out.count(this.named);
    out.i64(this.shift);
  }

  static read(reader: Reader): Lazy {
    const deleted = Codec.readOption(reader, () => Tag.read(reader));
    const retract = Codec.readOption(reader, () => Tag.read(reader));
    const named = Codec.number(reader, "a named seq");
    return new Lazy(deleted, retract, named, reader.i64());
  }

  /** `outer` applied over this one: the two as one pending tag. */
  absorb(outer: Lazy): void {
    this.delete = Tag.oldest(this.delete, outer.delete);
    this.retract = Tag.newest(this.retract, outer.retract);
    this.named = Math.max(this.named, outer.named);
    this.shift += outer.shift;
  }

  apply(run: Run): void {
    run.deleted = Tag.oldest(run.deleted, this.delete);
    const retract = this.retract;
    if (
      retract !== undefined &&
      (run.retracted === undefined || Tag.compare(run.retracted, retract) < 0)
    )
      run.held().retracted = retract;
    run.named = Math.max(run.named, this.named);
    run.depth = shifted(run.depth, this.shift);
  }
}
