/**
 * A text (architecture v2 §4.1): an order tree of its scalars' placements and a view tree of its
 * visible scalars, leaves `0x01 ‖ scalar(first) ‖ u16be(n) ‖ lp(utf8)` of 1–256 id-consecutive
 * scalars cut at every clock that is a multiple of 256 (protocol §2.5, unchanged).
 *
 * - A record's insert names its origins and its first id; its delete is a framed range.
 * - The sequencer places an insert by `FugueMax` on its writer's branch and writes it right after
 *   its visible left, with an override when its author's branch holds it after a tombstone the
 *   shared order puts after it; a delete becomes one op per head interval.
 * - Every other replica applies an insert right after its left, as the left's newest child, and a
 *   delete interval as one lazy tag and one view splice.
 * - A record's `B` folds its writer's in-flight records by the same placement, and a record
 *   resolves on it, applying each edit as it goes.
 *
 * `crates/sequence/src/v2/text.rs` is the same.
 */
import { EmbeddedInvalidArgumentError, EmbeddedInvariantError } from "../../lib/error";
import type { Reader } from "../../lib/reader";
import type { Writer as Bytes } from "../../lib/writer";
import { Digest, Grammar, TEXT } from "../digest";
import { ID, Id, type Writer } from "../id";
import type { Change } from "../op";
import { Values } from "../values";
import { Codec } from "./codec";
import { Frame, type Override } from "./frame";
import { Integrate } from "./integrate";
import type { Mint } from "./mint";
import { Order } from "./order";
import { type Interval, type Range, Resolve } from "./resolve";
import { Run } from "./run";
import { type Key, Memory, type Nodes, type Page } from "./store";
import { Lazy } from "./summary";
import { Tag, type Under } from "./tag";
import { type Hashes, type Leaf, View } from "./view";

const decoder = new TextDecoder("utf-8", { fatal: true });

/** A scalar run a leaf holds at most, and the clocks leaves are cut at. */
const LEAF = 256;

export const INSERT = 0x01;
export const DELETE = 0x02;

/** A text edit as a record carries it. */
export type TextEdit =
  | {
      readonly kind: "insert";
      readonly left: Id | undefined;
      readonly right: Id | undefined;
      readonly first: Id;
      readonly text: string;
    }
  | { readonly kind: "delete"; readonly range: Range };

/** A text op as a canonical entry carries it. */
export type TextOp =
  | {
      readonly kind: "insert";
      readonly left: Id | undefined;
      readonly first: Id;
      readonly text: string;
    }
  | { readonly kind: "delete"; readonly interval: Interval };

/**
 * A canonical op and where it applied: the visible scalars before it and the scalars it inserted or
 * took out.
 */
export interface Placed {
  readonly op: TextOp;
  readonly rank: number;
  readonly len: number;
}

/**
 * How an edit is placed: on whose branch, against what base, at what seq, whether the edit is that
 * writer's own (so it leaves overrides and FIX 4 marks), and whether its placement raises the
 * `named` watermark (only where collection reads it).
 */
export interface Placing {
  readonly writer: Writer;
  readonly base: number;
  readonly seq: number;
  readonly own: boolean;
  readonly names: boolean;
}

/** A FIX 4 mark as the container's index holds it, for expiry. */
export interface Mark {
  readonly writer: Writer;
  readonly seq: number;
  readonly first: Id;
  readonly last: Id;
}

/** Scalars in code points: a text's length as its ids count it. */
function scalars(text: string): number {
  let count = 0;
  for (const _ of text) count += 1;
  return count;
}

/** Id-consecutive scalars. */
class Piece {
  constructor(
    readonly first: Id,
    public text: string,
  ) {}

  get len(): number {
    return scalars(this.text);
  }

  static decode(leaf: Leaf): Piece {
    const first = Id.decode(leaf.bytes.subarray(1, ID + 1));
    if (first === undefined)
      throw new EmbeddedInvariantError("sequence: a text leaf with no first id");
    return new Piece(first, decoder.decode(leaf.bytes.subarray(ID + 7)));
  }

  static leaf(first: Id, text: string, len: number): Leaf {
    const bytes = new Grammar()
      .byte(TEXT)
      .id(first)
      .u16(Math.min(len, 0xffff))
      .lp(Values.utf8(text)).bytes;
    return { key: first.bytes, weight: len, bytes };
  }

  /** The pieces joined where id-consecutive and cut into leaves at clocks that are multiples of 256. */
  static leaves(pieces: readonly Piece[]): Leaf[] {
    const out: Leaf[] = [];
    let open: { start: Id; len: number } | undefined;
    let text = "";
    for (const piece of pieces) {
      let first = piece.first;
      let rest = piece.text;
      while (rest !== "") {
        const held = open;
        const joins =
          held !== undefined &&
          first.clock % LEAF !== 0 &&
          held.start.add(held.len - 1).precedes(first);
        if (!joins) {
          if (held !== undefined) {
            out.push(Piece.leaf(held.start, text, held.len));
            text = "";
          }
          open = { start: first, len: 0 };
        }
        const room = LEAF - (first.clock % LEAF);
        const cut = unit(rest, room);
        const taken = cut === rest.length ? scalars(rest) : room;
        text += rest.slice(0, cut);
        if (open !== undefined) open.len += taken;
        first = first.add(taken);
        rest = rest.slice(cut);
      }
    }
    if (open !== undefined) out.push(Piece.leaf(open.start, text, open.len));
    return out;
  }
}

/** The UTF-16 offset of scalar `at` in `text`. */
function unit(text: string, at: number): number {
  let seen = 0;
  let offset = 0;
  for (const ch of text) {
    if (seen === at) return offset;
    offset += ch.length;
    seen += 1;
  }
  return text.length;
}

/** `pieces` with `remove` scalars at `at` taken out and `insert` put there. */
function edit(
  pieces: readonly Piece[],
  at: number,
  remove: number,
  insertion: readonly [Id, string] | undefined,
): Piece[] {
  const end = at + remove;
  const out: Piece[] = [];
  let seen = 0;
  let insert = insertion;
  for (const piece of pieces) {
    const len = piece.len;
    const low = Math.min(Math.max(at, seen), seen + len) - seen;
    const high = Math.min(Math.max(end, seen), seen + len) - seen;
    const cut = unit(piece.text, low);
    const resume = unit(piece.text, high);
    if (low > 0) out.push(new Piece(piece.first, piece.text.slice(0, cut)));
    if (at < seen + len && insert !== undefined) {
      out.push(new Piece(insert[0], insert[1]));
      insert = undefined;
    }
    if (high < len) out.push(new Piece(piece.first.add(high), piece.text.slice(resume)));
    seen += len;
  }
  if (insert !== undefined) out.push(new Piece(insert[0], insert[1]));
  return out;
}

export class Text {
  readonly order: Order;
  readonly view: View;
  overrides: Override[] = [];
  marks: Mark[] = [];

  constructor(container: number) {
    this.order = new Order(container);
    this.view = new View(container);
  }

  /** The same version, edited apart: pages are shared until either path-copies them. */
  clone(): Text {
    const out = new Text(this.order.container);
    out.order.top = this.order.top;
    out.view.top = this.view.top;
    out.overrides = [...this.overrides];
    out.marks = [...this.marks];
    return out;
  }

  /** The text it renders: a whole-value read of the view. */
  render(nodes: Nodes): string {
    let out = "";
    for (const leaf of this.view.all(nodes)) out += Piece.decode(leaf).text;
    return out;
  }

  /** The text's view root, `H(root, 0x01 ‖ tree(L))`. */
  root(nodes: Nodes, hashes: Hashes): Uint8Array {
    const tree = this.view.digest(nodes, hashes);
    return Digest.root(new Grammar().byte(TEXT).raw(tree));
  }

  /** Splice the view at visible scalar `at`: `remove` scalars out, then `insert` in. */
  #splice(
    nodes: Nodes,
    at: number,
    remove: number,
    insert: readonly [Id, string] | undefined,
  ): void {
    const total = this.view.weight;
    const count = this.view.leaves;
    let low = 0;
    let high = 0;
    if (count > 0) {
      low = at > 0 ? (this.view.locate(nodes, at - 1)?.[0] ?? 0) : 0;
      high =
        at + remove < total ? (this.view.locate(nodes, at + remove)?.[0] ?? count - 1) : count - 1;
    }
    const from = count === 0 ? 0 : Math.max(low - 1, 0);
    const to = count === 0 ? 0 : Math.min(high + 2, count);
    // The leaves strictly between the one before the edit and the one at its end hold only scalars
    // it removes: they leave whole, read for their weight alone.
    const skips = high > low + 1;
    const [before, held] = this.view.span(nodes, from, skips ? low + 1 : to);
    const left = held.length;
    let skipped = 0;
    if (skips) {
      const [after, right] = this.view.span(nodes, high, to);
      let kept = 0;
      for (const leaf of held) kept += leaf.weight;
      skipped = after - before - kept;
      held.push(...right);
    }
    const pieces = held.map((leaf) => Piece.decode(leaf));
    const leaves = Piece.leaves(edit(pieces, at - before, remove - skipped, insert));
    // Leaves the edit left as they were keep their place: only the changed ones are replaced.
    const same = (kept: Leaf | undefined, made: Leaf | undefined): boolean =>
      kept !== undefined &&
      made !== undefined &&
      Values.bytes(kept.key, made.key) === 0 &&
      Values.bytes(kept.bytes, made.bytes) === 0;
    const right = held.length - left;
    const leading = Math.min(skips ? left : held.length, leaves.length);
    let beforeEdit = 0;
    while (beforeEdit < leading && same(held[beforeEdit], leaves[beforeEdit])) beforeEdit += 1;
    const trailing = Math.min(
      skips ? right : held.length,
      held.length - beforeEdit,
      leaves.length - beforeEdit,
    );
    let afterEdit = 0;
    while (
      afterEdit < trailing &&
      same(held[held.length - 1 - afterEdit], leaves[leaves.length - 1 - afterEdit])
    )
      afterEdit += 1;
    this.view.replace(
      nodes,
      from + beforeEdit,
      to - afterEdit,
      leaves.slice(beforeEdit, leaves.length - afterEdit),
    );
  }

  /** Apply another writer's canonical op: an insert right after its left, a delete interval. */
  /** `owner` is the writer a Head entry was written for, whose own its items are. */
  apply(nodes: Nodes, op: TextOp, tag: Tag, owner: Writer | undefined): void {
    if (op.kind === "delete") {
      this.#delete(nodes, op.interval, tag);
      return;
    }
    let at = 0;
    let depth = 0;
    let rank = 0;
    if (op.left !== undefined) {
      const spot = this.order.locate(nodes, op.left);
      if (spot === undefined)
        throw new EmbeddedInvariantError("sequence: an insert after an id the text does not hold");
      if (!spot.run.visible)
        throw new EmbeddedInvariantError("sequence: an insert after a scalar that does not render");
      at = spot.total + 1;
      depth = spot.depth + 1;
      rank = spot.visible + 1;
    }
    const len = scalars(op.text);
    const run = new Run(op.first, len, op.left, depth, tag);
    if (owner !== undefined && !owner.equals(op.first.writer)) run.held().owner = owner;
    this.order.insert(nodes, at, [run]);
    this.#splice(nodes, rank, 0, [op.first, op.text]);
  }

  #delete(nodes: Nodes, interval: Interval, tag: Tag): readonly [number, number] {
    const low = this.order.locate(nodes, interval.first);
    const high = this.order.locate(nodes, interval.last);
    if (low === undefined || high === undefined)
      throw new EmbeddedInvariantError("sequence: a delete of an id the text does not hold");
    const from = low.visible;
    const to = this.order.visibleBefore(nodes, high.total + 1);
    if (!low.run.visible || !high.run.visible || to <= from)
      throw new EmbeddedInvariantError("sequence: a delete interval whose ends do not render");
    this.order.tag(nodes, low.total, high.total + 1, new Lazy(tag));
    this.#splice(nodes, from, to - from, undefined);
    return [from, to - from];
  }

  /**
   * Place a record's edit on `placing.writer`'s branch at the head (or on a `B` it folds into): the
   * canonical ops it becomes, numbered on from `op.next`.
   */
  place(nodes: Nodes, edit: TextEdit, placing: Placing, op: { next: number }): Placed[] {
    return edit.kind === "insert"
      ? this.#insert(nodes, edit.left, edit.right, edit.first, edit.text, placing, op)
      : this.#select(nodes, edit.range, placing, op);
  }

  #insert(
    nodes: Nodes,
    left: Id | undefined,
    right: Id | undefined,
    first: Id,
    text: string,
    placing: Placing,
    op: { next: number },
  ): Placed[] {
    const frame = Frame.of(this.order, nodes, placing.writer, this.overrides);
    const placement = new Integrate(this.order, nodes, frame, placing.base).place(left, right);
    const tag = new Tag(placing.seq, op.next);
    op.next += 1;
    const len = scalars(text);
    const run = new Run(first, len, placement.canon, placement.depth, tag);
    if (placing.own && !first.writer.equals(placing.writer)) run.held().owner = placing.writer;
    if (placing.own && !same(placement.pred, placement.canon)) {
      const under: Under =
        placement.pred === undefined ? { kind: "start" } : { kind: "after", id: placement.pred };
      run.held().under = under;
      this.overrides.push({ writer: placing.writer, first, under, placed: tag });
    }
    const under = run.under;
    this.order.insert(nodes, placement.at, [run]);
    this.#splice(nodes, placement.rank, 0, [first, text]);
    if (placing.names)
      this.#name(nodes, placement.at, len, placement.rank, [left, right], under, placing.seq);
    return [
      {
        op: { kind: "insert", left: placement.canon, first, text },
        rank: placement.rank,
        len,
      },
    ];
  }

  /** A delete's range, expanded into the intervals it takes out here. */
  #select(nodes: Nodes, range: Range, placing: Placing, op: { next: number }): Placed[] {
    const frame = Frame.of(this.order, nodes, placing.writer, this.overrides);
    const resolve = new Resolve(this.order, nodes, placing.writer, placing.base);
    const passed = placing.own ? resolve.passed(frame, range.first, range.last) : [];
    const intervals = resolve.intervals(frame, range.first, range.last);
    if (passed.length > 0) {
      const writer = placing.writer;
      const seq = placing.seq;
      for (const [from, to] of passed)
        this.order.update(nodes, from, to, (run) => {
          const extra = run.held();
          extra.authored = [...extra.authored, [writer, seq]];
        });
      this.marks.push({ writer, seq, first: range.first, last: range.last });
    }
    const out: Placed[] = [];
    for (const interval of intervals) {
      const tag = new Tag(placing.seq, op.next);
      op.next += 1;
      const [rank, len] = this.#delete(nodes, interval, tag);
      out.push({ op: { kind: "delete", interval }, rank, len });
    }
    return out;
  }

  /**
   * Raise `named` to `seq` (§8.3) on what the placement at `at` can be read through: its resolved
   * origins, the tombstones between it and the next visible item, and its override's target. Each
   * is one lazy raise.
   */
  #name(
    nodes: Nodes,
    at: number,
    len: number,
    rank: number,
    origins: readonly (Id | undefined)[],
    under: Under | undefined,
    seq: number,
  ): void {
    const raise = new Lazy(undefined, undefined, seq);
    const gap = at + len;
    const next = this.order.seekVisible(nodes, rank + len)?.total ?? this.order.total;
    if (next > gap) this.order.tag(nodes, gap, next, raise);
    const named: Id[] = [];
    for (const id of origins) if (id !== undefined) named.push(id);
    if (under?.kind === "after") named.push(under.id);
    for (const id of named) {
      const spot = this.order.locate(nodes, id);
      if (spot !== undefined) this.order.tag(nodes, spot.total, spot.total + 1, raise);
    }
  }

  /**
   * Resolve a record's positional changes on this `B` (its writer's branch at `base`, its in-flight
   * records folded), applying each as it goes: the record's edits.
   */
  resolve(nodes: Nodes, changes: readonly Change[], placing: Placing, mint: Mint): TextEdit[] {
    const out: TextEdit[] = [];
    const op = { next: 0 };
    changes.forEach((change, frame) => {
      let made: TextEdit;
      if (change.kind === "insert") {
        if (change.text === "") return;
        const branch = Frame.of(this.order, nodes, placing.writer, this.overrides);
        const [left, right] = new Resolve(this.order, nodes, placing.writer, placing.base).gap(
          branch,
          change.rank,
        );
        const len = scalars(change.text);
        made = { kind: "insert", left, right, first: mint.take(len), text: change.text };
      } else if (change.kind === "delete") {
        if (change.len === 0) return;
        const [first, last] = new Resolve(this.order, nodes, placing.writer, placing.base).range(
          change.rank,
          change.len,
        );
        made = { kind: "delete", range: { first, last, frame } };
      } else throw new EmbeddedInvalidArgumentError("a change a text does not take");
      this.place(nodes, made, placing, op);
      out.push(made);
    });
    return out;
  }

  /** This version whole, in a store of its own: what a push reads as `B`'s start. */
  load(nodes: Nodes): Memory {
    const out = new Memory();
    const pages: (readonly [Key, Page])[] = [];
    this.order.nodes(nodes, pages);
    this.view.nodes(nodes, pages);
    for (const [key, page] of pages) {
      if (page.tree === "order" && page.body.kind === "leaf")
        for (const run of page.body.runs)
          out.index(this.order.container, run.first, run.len, key.position);
      out.adopt(key, page);
    }
    return out;
  }

  /** `0x01 opt(left) opt(right) first lp(utf8)` or `0x02 range`. */
  static writeEdit(this: void, edit: TextEdit, out: Bytes): void {
    if (edit.kind === "insert") {
      out.byte(INSERT);
      Codec.optId(out, edit.left);
      Codec.optId(out, edit.right);
      Codec.id(out, edit.first);
      out.str(edit.text);
    } else {
      out.byte(DELETE);
      Codec.range(out, edit.range);
    }
  }

  static readEdit(this: void, tag: number, reader: Reader): TextEdit {
    if (tag === INSERT) {
      const left = Codec.readOptId(reader);
      const right = Codec.readOptId(reader);
      const first = Codec.readId(reader);
      return { kind: "insert", left, right, first, text: reader.str() };
    }
    return { kind: "delete", range: Codec.readRange(reader) };
  }

  /** The scalars it mints. */
  static minted(this: void, edit: TextEdit): number {
    return edit.kind === "insert" ? scalars(edit.text) : 0;
  }

  /** `0x01 opt(left) first lp(utf8)` or `0x02 interval`. */
  static writeOp(this: void, op: TextOp, out: Bytes): void {
    if (op.kind === "insert") {
      out.byte(INSERT);
      Codec.optId(out, op.left);
      Codec.id(out, op.first);
      out.str(op.text);
    } else {
      out.byte(DELETE);
      Codec.interval(out, op.interval);
    }
  }

  static readOp(this: void, tag: number, reader: Reader): TextOp {
    if (tag === INSERT) {
      const left = Codec.readOptId(reader);
      const first = Codec.readId(reader);
      return { kind: "insert", left, first, text: reader.str() };
    }
    return { kind: "delete", interval: Codec.readInterval(reader) };
  }
}

function same(a: Id | undefined, b: Id | undefined): boolean {
  return a === undefined ? b === undefined : a.equals(b);
}
