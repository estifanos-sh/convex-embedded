/**
 * One order-tree entry (architecture v2 §3.1): a run of key-consecutive placements with one parent
 * and one placing entry. Item `i` of a run is a child of item `i - 1`, so a run is a chain in the
 * origin tree and its items' depths rise by one. What few runs carry (a move's item, an override, a
 * retraction, FIX 4 marks) is held apart, so a page of runs stays small to copy along a write's
 * path.
 *
 * A run keeps no origins: an author's own items are known to every record of its writer, so its
 * resolved origins are never read, and every other branch derives them from the tree. What drop
 * rule 3 asks of them, whether a placement above the floor names a tombstone, is the `named`
 * watermark its placement raised. `crates/sequence/src/v2/run.rs` is the same.
 */
import type { Reader } from "../../lib/reader";
import type { Writer as Bytes } from "../../lib/writer";
import { type Id, WRITER, Writer } from "../id";
import { Codec } from "./codec";
import { Tag, type Under } from "./tag";

export class Extra {
  constructor(
    /** The item a move's placement places; absent when the placement is keyed by its item. */
    public item?: Id,
    public under?: Under,
    public retracted?: Tag,
    /** Per writer, the seq of a placed record of that writer that deleted the run (FIX 4). */
    public authored: readonly (readonly [Writer, number])[] = [],
    /**
     * The writer whose branch placed the run as its own when its items are another writer's: a
     * Head written for that writer's record, minted under the record's Head writer.
     */
    public owner?: Writer,
  ) {}

  get empty(): boolean {
    return (
      this.item === undefined &&
      this.under === undefined &&
      this.retracted === undefined &&
      this.authored.length === 0 &&
      this.owner === undefined
    );
  }

  clone(): Extra {
    return new Extra(this.item, this.under, this.retracted, this.authored, this.owner);
  }
}

export class Run {
  /**
   * Item `i` was placed by the entry `i` after the first's (one item an entry, as a writer types),
   * each at the first's op; otherwise every item was placed by the first's.
   */
  stride = false;
  /** The first entry that took the placement out. */
  deleted: Tag | undefined;
  /** The head seq the drop that took the run out of every view was appended at. */
  dropped: number | undefined;
  /** The newest seq a placement made the run readable at (§8.3). */
  named = 0;
  extra: Extra | undefined;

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
    out.dropped = this.dropped;
    out.named = this.named;
    out.extra = this.extra?.clone();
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
    return this.extra?.authored ?? [];
  }

  get visible(): boolean {
    return this.deleted === undefined && this.retracted === undefined;
  }

  /** The held-apart fields, made when first written. */
  held(): Extra {
    this.extra ??= new Extra();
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
    tail.deleted = this.deleted;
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

  /** The run `next` joined onto this one. */
  absorb(next: Run): void {
    this.stride = this.stride || next.stride || !next.placed.equals(this.placed);
    this.len += next.len;
  }

  /** Whether `next`, right after this run in the order, continues it. */
  joins(next: Run): boolean {
    const last = this.last;
    return (
      last.precedes(next.first) &&
      last.equals(next.parent) &&
      next.depth === this.depth + this.len &&
      this.#continues(next) &&
      same(next.deleted, this.deleted) &&
      next.dropped === this.dropped &&
      next.named === this.named &&
      this.extra?.item === undefined &&
      next.extra?.item === undefined &&
      next.extra?.under === undefined &&
      same(next.retracted, this.retracted) &&
      sameAuthored(next.authored, this.authored) &&
      next.author.equals(this.author)
    );
  }

  /**
   * `first u32(len) u32(depth) opt(parent) tag(placed) opt(tag(deleted)) opt(u64(dropped))
   * u64(named) opt(extra)`, `extra := opt(item) opt(under) opt(tag(retracted))
   * count (writer u64(seq))* opt(writer)`, `under := 0x00 | 0x01 id`.
   */
  write(out: Bytes): void {
    Codec.id(out, this.first);
    out.u32(this.len);
    out.u32(this.depth);
    Codec.optId(out, this.parent);
    this.placed.write(out);
    out.bool(this.stride);
    Codec.option(out, this.deleted, (held) => held.write(out));
    Codec.option(out, this.dropped, (held) => out.count(held));
    out.count(this.named);
    Codec.option(out, this.extra, (extra) => {
      Codec.optId(out, extra.item);
      Codec.option(out, extra.under, (under) => {
        if (under.kind === "start") out.byte(0);
        else {
          out.byte(1);
          Codec.id(out, under.id);
        }
      });
      Codec.option(out, extra.retracted, (held) => held.write(out));
      out.count(extra.authored.length);
      for (const [writer, seq] of extra.authored) {
        out.raw(writer.bytes);
        out.count(seq);
      }
      Codec.option(out, extra.owner, (owner) => out.raw(owner.bytes));
    });
  }

  static read(reader: Reader): Run {
    const first = Codec.readId(reader);
    const run = new Run(first, reader.u32(), undefined, 0, new Tag(0, 0));
    run.depth = reader.u32();
    run.parent = Codec.readOptId(reader);
    run.placed = Tag.read(reader);
    run.stride = reader.bool();
    run.deleted = Codec.readOption(reader, () => Tag.read(reader));
    run.dropped = Codec.readOption(reader, () => Codec.number(reader, "a drop seq"));
    run.named = Codec.number(reader, "a named seq");
    run.extra = Codec.readOption(reader, () => {
      const item = Codec.readOptId(reader);
      const under = Codec.readOption(reader, (): Under =>
        reader.tag(2) === 0 ? { kind: "start" } : { kind: "after", id: Codec.readId(reader) },
      );
      const retracted = Codec.readOption(reader, () => Tag.read(reader));
      const count = reader.count();
      const authored: (readonly [Writer, number])[] = [];
      for (let at = 0; at < count; at++) {
        const writer = new Writer(reader.take(WRITER).slice());
        authored.push([writer, Codec.number(reader, "an authored seq")]);
      }
      const owner = Codec.readOption(reader, () => new Writer(reader.take(WRITER).slice()));
      return new Extra(item, under, retracted, authored, owner);
    });
    return run;
  }
}

function same(a: Tag | undefined, b: Tag | undefined): boolean {
  return a === undefined ? b === undefined : a.equals(b);
}

function sameAuthored(
  a: readonly (readonly [Writer, number])[],
  b: readonly (readonly [Writer, number])[],
): boolean {
  return (
    a.length === b.length &&
    a.every(([writer, seq], at) => {
      const other = b[at];
      return other !== undefined && writer.equals(other[0]) && seq === other[1];
    })
  );
}
