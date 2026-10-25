/**
 * What an order-tree node knows of its subtree: counts and maxima that a descent prunes by, and the
 * lazy tags a range write leaves on the O(log n) nodes covering it. A child's lazy tags live on its
 * entry in its parent page, so pushing them one level down rewrites only the page a path already
 * rewrites. `crates/sequence/src/v2/summary.rs` is the same.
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
    /**
     * The newest placement seq among all items, 0 when none: what an entry placed before it may not
     * take (`Text.apply`).
     */
    public latest = 0,
    /** The least depth of a run's first item, `DEEPEST` when empty. */
    public depth = DEEPEST,
    /** The newest drop seq among the dropped items, 0 when none. */
    public dropped = 0,
    /** The newest seq that took an item out, 0 when none. */
    public removed = 0,
    /**
     * The least seq a dropped run waits for before a purge may take it: its drop or its `named`
     * watermark, the later; `Infinity` when none is dropped. A purge at a pin descends only where
     * one is ready.
     */
    public waits = Number.POSITIVE_INFINITY,
    /**
     * A floor below which no tombstone a drop may take lies: each undropped item taken out waits
     * for the seq that took it out and its `named` watermark, the later; `Infinity` when none is
     * taken out. A pending delete or retraction lowers it to its own seq, so it may be below what
     * the items wait for, never above: a drop's walk enters only subtrees it admits.
     */
    public due = Number.POSITIVE_INFINITY,
    /**
     * The oldest placement seq among the undropped items, `Infinity` when none: a placement descends
     * only where an item every base at or past it knows stands (`Integrate.place`).
     */
    public earliest = Number.POSITIVE_INFINITY,
  ) {}

  static of(run: Run): Summary {
    return new Summary().load(run);
  }

  /** This summary made `run`'s. */
  load(run: Run): this {
    const visible = run.visible;
    const len = run.len;
    this.total = len;
    this.visible = visible ? len : 0;
    this.undropped = run.dropped === undefined ? len : 0;
    const last = run.placed.seq + (run.stride ? len - 1 : 0);
    this.newest = visible ? last : 0;
    this.latest = last;
    this.earliest = run.dropped === undefined ? run.placed.seq : Number.POSITIVE_INFINITY;
    this.depth = run.depth;
    this.dropped = run.dropped ?? 0;
    this.removed = run.removed;
    this.waits =
      run.dropped === undefined ? Number.POSITIVE_INFINITY : Math.max(run.dropped, run.named);
    const taken = run.taken;
    this.due =
      run.dropped === undefined && !visible && taken !== undefined
        ? Math.max(taken, run.named)
        : Number.POSITIVE_INFINITY;
    return this;
  }

  /** This summary made `other`'s. */
  assign(other: Summary): void {
    this.total = other.total;
    this.visible = other.visible;
    this.undropped = other.undropped;
    this.newest = other.newest;
    this.latest = other.latest;
    this.depth = other.depth;
    this.dropped = other.dropped;
    this.removed = other.removed;
    this.waits = other.waits;
    this.due = other.due;
    this.earliest = other.earliest;
  }

  clone(): Summary {
    return new Summary(
      this.total,
      this.visible,
      this.undropped,
      this.newest,
      this.latest,
      this.depth,
      this.dropped,
      this.removed,
      this.waits,
      this.due,
      this.earliest,
    );
  }

  add(other: Summary): void {
    this.total += other.total;
    this.visible += other.visible;
    this.undropped += other.undropped;
    this.newest = Math.max(this.newest, other.newest);
    this.latest = Math.max(this.latest, other.latest);
    this.depth = Math.min(this.depth, other.depth);
    this.dropped = Math.max(this.dropped, other.dropped);
    this.removed = Math.max(this.removed, other.removed);
    this.waits = Math.min(this.waits, other.waits);
    this.due = Math.min(this.due, other.due);
    this.earliest = Math.min(this.earliest, other.earliest);
  }

  write(out: Bytes): void {
    out.count(this.total);
    out.count(this.visible);
    out.count(this.undropped);
    out.count(this.newest);
    out.count(this.latest);
    out.count(this.earliest === Number.POSITIVE_INFINITY ? 0 : this.earliest + 1);
    out.u32(this.depth);
    out.count(this.dropped);
    out.count(this.removed);
    out.count(this.waits === Number.POSITIVE_INFINITY ? 0 : this.waits);
    out.count(this.due === Number.POSITIVE_INFINITY ? 0 : this.due);
  }

  static read(reader: Reader): Summary {
    const number = (): number => Codec.number(reader, "a summary count");
    const total = number();
    const visible = number();
    const undropped = number();
    const newest = number();
    const latest = number();
    const earliest = number();
    const depth = reader.u32();
    const dropped = number();
    const removed = number();
    const waits = number();
    const due = number();
    return new Summary(
      total,
      visible,
      undropped,
      newest,
      latest,
      depth,
      dropped,
      removed,
      waits === 0 ? Number.POSITIVE_INFINITY : waits,
      due === 0 ? Number.POSITIVE_INFINITY : due,
      earliest === 0 ? Number.POSITIVE_INFINITY : earliest - 1,
    );
  }

  static sum(parts: Iterable<Summary>): Summary {
    const out = new Summary();
    for (const part of parts) out.add(part);
    return out;
  }

  /** The summary once `lazy` covers the subtree. */
  under(lazy: Lazy): Summary {
    const out = this.clone();
    out.cover(lazy);
    return out;
  }

  /** This summary made what it is once `lazy` covers the subtree. */
  cover(lazy: Lazy): void {
    if (lazy.delete !== undefined)
      this.removed =
        this.visible > 0 || (this.removed === 0 && this.total > 0)
          ? lazy.delete.seq
          : Math.min(this.removed, lazy.delete.seq);
    if (this.undropped > 0)
      for (const tag of [lazy.delete, lazy.retract])
        if (tag !== undefined) this.due = Math.min(this.due, tag.seq);
    if (lazy.delete !== undefined || lazy.retract !== undefined) {
      this.visible = 0;
      this.newest = 0;
    }
    if (this.depth !== DEEPEST) this.depth = shifted(this.depth, lazy.shift);
    if (this.waits !== Number.POSITIVE_INFINITY) this.waits = Math.max(this.waits, lazy.named);
    if (this.due !== Number.POSITIVE_INFINITY) this.due = Math.max(this.due, lazy.named);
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
  /** A retraction covering the subtree; combined by the newest. */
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
    // A tag pending over a run is older than no delete under it: a write below it pushes it down
    // first. So it takes out only what nothing took out yet.
    if (run.deleted === undefined) {
      run.deleted = this.delete;
      run.slope = 0;
    } else if (run.slope === 0) run.deleted = Tag.oldest(run.deleted, this.delete);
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
