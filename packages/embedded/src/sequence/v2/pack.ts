/**
 * A stored order page's runs, packed against each other ({@link Pages}): a page names its
 * writers once, and each run spells its ids, depth and tags as differences from the run before it,
 * so a run of a fragmented text costs a few bytes rather than its ids' 50. Only a stored leaf page
 * is packed.
 *
 * `count(writers) writer* count(leaves) (count(runs) run*)*`, a run being
 * `u8(flags) [u64(writer)] i64(clock) u32(len) i64(depth) [id(parent)] i64(seq) u32(op)
 * [i64(seq) u32(op) u8(slope)] [i64(dropped)] [i64(named)] [extra]`. An id is
 * `u64(writer) i64(clock)`, its clock against the writer's next (the clock after the last run of
 * it the page holds before); a run's depth is against the end of the run before, its seq against
 * that run's, and its delete, drop, named and extra seqs against its own placement.
 *
 * A node's children are packed the same way: `count(writers) writer* count(children) child*`, a
 * child being `u8(flags) [id(anchor) i64(version) | key] summary lazy u64(bytes) [id(anchor)]`:
 * its key the one before's, or its anchor and version (its tree, container and level the page's
 * children's), or whole; its version against the key before's, and an id's clock against the last
 * of its writer the page wrote.
 * `crates/sequence/src/v2/pack.rs` writes the same bytes.
 */
import type { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import { Id, WRITER, Writer } from "../id";
import { Codec } from "./codec";
import { Child } from "./order";
import { Extra, Run } from "./run";
import { Key, Position } from "./store";
import { Lazy, Summary } from "./summary";
import { Tag, type Under } from "./tag";
import type { Pages } from "../../../../../docs/spec/storage/component/versions.md";

const PARENT = 0b11;
const BEFORE = 1;
const NAMED_ID = 2;
const DELETED = 1 << 2;
const DROPPED = 1 << 3;
const EXTRA = 1 << 4;
const STRIDE = 1 << 5;
const NAMED = 1 << 6;
const SAME = 1 << 7;
const SAME_KEY = 1;
const ANCHOR = 1 << 1;
const WHOLE_KEY = 1 << 2;

/** The run before, as the next is spelled against it. */
interface Before {
  readonly writer: Writer;
  readonly clock: number;
  readonly len: number;
  readonly depth: number;
  readonly seq: number;
}

/** The state a page's runs are spelled against: its writers, each one's next clock, and the run before. */
export class Pack {
  readonly #writers: Writer[] = [];
  readonly #index = new Map<string, number>();
  readonly #clocks: number[] = [];
  #before: Before | undefined;

  /** `leaves`, each its runs, as one stored page's packed body. */
  static write(this: void, out: Bytes, leaves: readonly (readonly Run[])[]): void {
    const pack = new Pack();
    for (const runs of leaves) for (const run of runs) pack.#name(run);
    out.count(pack.#writers.length);
    for (const writer of pack.#writers) out.raw(writer.bytes);
    out.count(leaves.length);
    for (const runs of leaves) {
      out.count(runs.length);
      for (const run of runs) pack.#run(out, run);
    }
  }

  /** The encoded size of `runs` packed as a page of their own. */
  static size(this: void, runs: readonly Run[]): number {
    return Bytes.encode((out) => Pack.write(out, [runs])).length;
  }

  static read(this: void, reader: Reader): Run[][] {
    const pack = new Pack();
    const writers = reader.count();
    for (let at = 0; at < writers; at++) pack.#add(new Writer(reader.take(WRITER).slice()));
    const count = reader.count();
    const leaves: Run[][] = [];
    for (let leaf = 0; leaf < count; leaf++) {
      const held = reader.count();
      const runs: Run[] = [];
      for (let at = 0; at < held; at++) runs.push(pack.#readRun(reader));
      leaves.push(runs);
    }
    return leaves;
  }

  /** A node's children, as `position`'s page writes them. */
  static writeChildren(
    this: void,
    out: Bytes,
    position: Position,
    children: readonly Child[],
  ): void {
    const pack = new Pack();
    for (const child of children) {
      const derived = Pack.#derived(position, child.key);
      if (derived !== undefined) pack.#add(derived.writer);
      if (child.anchor !== undefined) pack.#add(child.anchor.writer);
    }
    out.count(pack.#writers.length);
    for (const writer of pack.#writers) out.raw(writer.bytes);
    out.count(children.length);
    let version = 0;
    let before: Key | undefined;
    for (const child of children) {
      const derived = Pack.#derived(position, child.key);
      let flags = 0;
      if (before?.key === child.key.key) flags |= SAME_KEY;
      else if (derived === undefined) flags |= WHOLE_KEY;
      if (child.anchor !== undefined) flags |= ANCHOR;
      out.byte(flags);
      if ((flags & SAME_KEY) === 0) {
        if (derived === undefined) child.key.write(out);
        else {
          pack.#next(out, derived);
          out.i64(child.key.version - version);
        }
        version = child.key.version;
      }
      child.summary.write(out);
      child.lazy.write(out);
      out.count(child.bytes);
      if (child.anchor !== undefined) pack.#next(out, child.anchor);
      before = child.key;
    }
  }

  static readChildren(this: void, reader: Reader, position: Position): Child[] {
    const pack = new Pack();
    const writers = reader.count();
    for (let at = 0; at < writers; at++) pack.#add(new Writer(reader.take(WRITER).slice()));
    const count = reader.count();
    const children: Child[] = [];
    let version = 0;
    for (let at = 0; at < count; at++) {
      const flags = reader.byte();
      if ((flags & ~(SAME_KEY | ANCHOR | WHOLE_KEY)) !== 0) reader.refuse("a packed child's flags");
      let key: Key;
      if ((flags & SAME_KEY) !== 0) {
        const held = children.at(-1);
        if (held === undefined) return reader.refuse("a child before");
        key = held.key;
      } else if ((flags & WHOLE_KEY) !== 0) key = Key.read(reader);
      else {
        const anchor = pack.#readNext(reader);
        if (position.level === 0) reader.refuse("a child of a leaf");
        key = new Key(
          new Position("order", position.container, position.level - 1, anchor.bytes),
          Pack.#sum(reader, version),
        );
      }
      version = key.version;
      const summary = Summary.read(reader);
      const lazy = Lazy.read(reader);
      const bytes = Codec.number(reader, "a page's bytes");
      const anchor = (flags & ANCHOR) === 0 ? undefined : pack.#readNext(reader);
      children.push(new Child(key, summary, lazy, bytes, anchor));
    }
    return children;
  }

  /** The anchor of a child key the page's own position gives every other part of. */
  static #derived(this: void, position: Position, key: Key): Id | undefined {
    const child = key.position;
    return child.tree === "order" &&
      child.container === position.container &&
      child.level + 1 === position.level
      ? Id.decode(child.anchor)
      : undefined;
  }

  /** `id`, its clock against the last of its writer written, which it becomes. */
  #next(out: Bytes, id: Id): void {
    const at = this.#writer(id.writer);
    out.count(at);
    out.i64(id.clock - (this.#clocks[at] ?? 0));
    this.#clocks[at] = id.clock;
  }

  #readNext(reader: Reader): Id {
    const writer = this.#readWriter(reader);
    const clock = Pack.#sum(reader, this.#clocks[writer] ?? 0);
    this.#clocks[writer] = clock;
    return new Id(this.#writers[writer] as Writer, clock);
  }

  #add(writer: Writer): number {
    const held = this.#index.get(writer.hex);
    if (held !== undefined) return held;
    this.#index.set(writer.hex, this.#writers.length);
    this.#writers.push(writer);
    this.#clocks.push(0);
    return this.#writers.length - 1;
  }

  /** Every writer `run` names, into the table in the order it names them. */
  #name(run: Run): void {
    this.#add(run.first.writer);
    if (run.parent !== undefined) this.#add(run.parent.writer);
    const extra = run.extra;
    if (extra === undefined) return;
    for (const id of [extra.item, extra.next, extra.latest])
      if (id !== undefined) this.#add(id.writer);
    if (extra.under?.kind === "after") this.#add(extra.under.id.writer);
    for (const [writer] of extra.authored) this.#add(writer);
    if (extra.owner !== undefined) this.#add(extra.owner);
  }

  #writer(writer: Writer): number {
    return this.#index.get(writer.hex) ?? 0;
  }

  #id(out: Bytes, id: Id): void {
    const at = this.#writer(id.writer);
    out.count(at);
    out.i64(id.clock - (this.#clocks[at] ?? 0));
  }

  #run(out: Bytes, run: Run): void {
    const before = this.#before;
    const parent = run.parent;
    let flags =
      parent === undefined
        ? 0
        : before !== undefined &&
            parent.writer.equals(before.writer) &&
            parent.clock === before.clock + before.len - 1
          ? BEFORE
          : NAMED_ID;
    if (run.deleted !== undefined) flags |= DELETED;
    if (run.dropped !== undefined) flags |= DROPPED;
    if (run.extra !== undefined) flags |= EXTRA;
    if (run.stride) flags |= STRIDE;
    if (run.named !== 0) flags |= NAMED;
    const same = before !== undefined && before.writer.equals(run.first.writer);
    if (same) flags |= SAME;
    out.byte(flags);
    const at = this.#writer(run.first.writer);
    if (!same) out.count(at);
    out.i64(run.first.clock - (this.#clocks[at] ?? 0));
    out.u32(run.len);
    out.i64(run.depth - (before === undefined ? 0 : before.depth + before.len));
    if ((flags & PARENT) === NAMED_ID && parent !== undefined) this.#id(out, parent);
    const seq = run.placed.seq;
    out.i64(seq - (before?.seq ?? 0));
    out.u32(run.placed.op);
    if (run.deleted !== undefined) {
      out.i64(run.deleted.seq - seq);
      out.u32(run.deleted.op);
      out.byte(run.slope === 0 ? 0 : run.slope === 1 ? 1 : 2);
    }
    if (run.dropped !== undefined) out.i64(run.dropped - seq);
    if (run.named !== 0) out.i64(run.named - seq);
    if (run.extra !== undefined) this.#extra(out, run.extra, seq);
    this.#clocks[at] = run.first.clock + run.len;
    this.#before = {
      writer: run.first.writer,
      clock: run.first.clock,
      len: run.len,
      depth: run.depth,
      seq,
    };
  }

  #extra(out: Bytes, extra: Extra, seq: number): void {
    Codec.option(out, extra.item, (id) => this.#id(out, id));
    Codec.option(out, extra.under, (under) => {
      if (under.kind === "start") out.byte(0);
      else {
        out.byte(1);
        this.#id(out, under.id);
      }
      out.count(extra.pin);
    });
    Codec.option(out, extra.retracted, (held) => {
      out.i64(held.seq - seq);
      out.u32(held.op);
    });
    out.count(extra.authored.length);
    for (const [writer, at] of extra.authored) {
      out.count(this.#writer(writer));
      out.i64(at - seq);
    }
    Codec.option(out, extra.owner, (owner) => out.count(this.#writer(owner)));
    Codec.option(out, extra.next, (id) => this.#id(out, id));
    Codec.option(out, extra.latest, (id) => this.#id(out, id));
  }

  #readWriter(reader: Reader): number {
    const index = Codec.number(reader, "a writer of the page");
    return index < this.#writers.length ? index : reader.refuse("a writer of the page");
  }

  /** `base` plus the difference read next, refused unless it is a safe count. */
  static #sum(this: void, reader: Reader, base: number): number {
    const value = base + reader.i64();
    return Number.isSafeInteger(value) && value >= 0 ? value : reader.refuse("a packed count");
  }

  #readId(reader: Reader): Id {
    const writer = this.#readWriter(reader);
    return new Id(this.#writers[writer] as Writer, Pack.#sum(reader, this.#clocks[writer] ?? 0));
  }

  #readRun(reader: Reader): Run {
    const before = this.#before;
    const flags = reader.byte();
    let writer: number;
    if ((flags & SAME) === 0) writer = this.#readWriter(reader);
    else {
      if (before === undefined) return reader.refuse("a run before");
      writer = this.#writer(before.writer);
    }
    const clock = Pack.#sum(reader, this.#clocks[writer] ?? 0);
    const len = reader.u32();
    const depth = Pack.#sum(reader, before === undefined ? 0 : before.depth + before.len);
    if (depth > 0xffff_ffff) reader.refuse("a depth");
    const first = new Id(this.#writers[writer] as Writer, clock);
    let parent: Id | undefined;
    const form = flags & PARENT;
    if (form === BEFORE) {
      if (before === undefined) return reader.refuse("a run before");
      parent = new Id(before.writer, before.clock + before.len - 1);
    } else if (form === NAMED_ID) parent = this.#readId(reader);
    else if (form !== 0) reader.refuse("a parent's form");
    const seq = Pack.#sum(reader, before?.seq ?? 0);
    const run = new Run(first, len, parent, depth, new Tag(seq, reader.u32()));
    run.stride = (flags & STRIDE) !== 0;
    if ((flags & DELETED) !== 0) {
      const deleted = Pack.#sum(reader, seq);
      run.deleted = new Tag(deleted, reader.u32());
      const slope = reader.tag(3);
      run.slope = slope === 0 ? 0 : slope === 1 ? 1 : -1;
    }
    if ((flags & DROPPED) !== 0) run.dropped = Pack.#sum(reader, seq);
    if ((flags & NAMED) !== 0) run.named = Pack.#sum(reader, seq);
    if ((flags & EXTRA) !== 0) run.extra = this.#readExtra(reader, seq);
    this.#clocks[writer] = clock + len;
    this.#before = { writer: first.writer, clock, len, depth, seq };
    return run;
  }

  #readExtra(reader: Reader, seq: number): Extra {
    const item = Codec.readOption(reader, () => this.#readId(reader));
    let pin = 0;
    const under = Codec.readOption(reader, (): Under => {
      const held: Under =
        reader.tag(2) === 0 ? { kind: "start" } : { kind: "after", id: this.#readId(reader) };
      pin = Codec.number(reader, "an override's floor");
      return held;
    });
    const retracted = Codec.readOption(reader, () => {
      const held = Pack.#sum(reader, seq);
      return new Tag(held, reader.u32());
    });
    const count = reader.count();
    const authored: (readonly [Writer, number])[] = [];
    for (let at = 0; at < count; at++) {
      const writer = this.#writers[this.#readWriter(reader)] as Writer;
      authored.push([writer, Pack.#sum(reader, seq)]);
    }
    const owner = Codec.readOption(reader, () => this.#writers[this.#readWriter(reader)] as Writer);
    const next = Codec.readOption(reader, () => this.#readId(reader));
    const latest = Codec.readOption(reader, () => this.#readId(reader));
    const extra = new Extra(item, under, retracted, authored, owner, next, latest);
    extra.pin = pin;
    return extra;
  }
}
