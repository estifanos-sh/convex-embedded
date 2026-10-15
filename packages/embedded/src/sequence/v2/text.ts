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
 *   delete interval as one lazy tag.
 * - A record's `B` folds its writer's in-flight records by the same placement, and a record
 *   resolves on it, applying each edit as it goes: the cursor its rank read is the one its
 *   placement inserts at.
 *
 * Placement changes the order and the visible text (the rope) and marks the stretch of visible
 * text it changed; the view is that text projected into canonical leaves, regenerated over the
 * marked stretches when a root is read or the trees persist. `crates/sequence/src/v2/text.rs` is
 * the same.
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
import { type Child, Order, type Spot } from "./order";
import { type Interval, type Range, Resolve } from "./resolve";
import { Rope } from "./rope";
import { Run } from "./run";
import type { Nodes } from "./store";
import { Lazy } from "./summary";
import { Tag, type Under } from "./tag";
import { type Hashes, type Item, type Leaf, View } from "./view";

const decoder = new TextDecoder("utf-8", { fatal: true });

/** A scalar run a leaf holds at most, and the clocks leaves are cut at. */
const LEAF = 256;

/**
 * Stretches closer than this are projected as one: a projection reads the leaf before a stretch's
 * and the one after, at most two leaves each side, so two stretches this far apart never read each
 * other's leaves.
 */
const NEAR = 2 * LEAF + 1;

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
  for (let at = 0; at < text.length; at++) {
    const code = text.charCodeAt(at);
    if (code >= 0xd800 && code <= 0xdbff && at + 1 < text.length) at += 1;
    count += 1;
  }
  return count;
}

/** The UTF-16 offset of scalar `at` in `text`. */
function unit(text: string, at: number): number {
  let seen = 0;
  let offset = 0;
  while (seen < at && offset < text.length) {
    const code = text.charCodeAt(offset);
    offset += code >= 0xd800 && code <= 0xdbff && offset + 1 < text.length ? 2 : 1;
    seen += 1;
  }
  return offset;
}

/** Id-consecutive scalars. */
class Piece {
  constructor(
    readonly first: Id,
    readonly text: string,
  ) {}

  static decode(leaf: Leaf): Piece {
    const first = Id.decode(leaf.bytes.subarray(1, ID + 1));
    if (first === undefined)
      throw new EmbeddedInvariantError("sequence: a text leaf with no first id");
    return new Piece(first, decoder.decode(leaf.bytes.subarray(ID + 7)));
  }

  static leaf(first: Id, text: string, len: number): Leaf {
    const utf8 = Values.utf8(text);
    const key = first.bytes;
    const bytes = new Grammar(ID + 7 + utf8.length)
      .byte(TEXT)
      .raw(key)
      .u16(Math.min(len, 0xffff))
      .lp(utf8).bytes;
    return { key, weight: len, bytes };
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

/**
 * A stretch of visible text the order changed since the view was last projected: ranks `lo..hi`
 * now, which held `hi - lo - delta` scalars in the view.
 */
interface Stretch {
  lo: number;
  hi: number;
  delta: number;
}

/** A version's tops as persisted: the order's and the view's. */
export interface Roots {
  readonly order: Child | undefined;
  readonly view: Item | undefined;
}

const sameLeaf = (held: Leaf, made: Leaf): boolean =>
  Values.bytes(held.key, made.key) === 0 && Values.bytes(held.bytes, made.bytes) === 0;

export class Text {
  order: Order;
  view: View;
  overrides: Override[] = [];
  marks: Mark[] = [];
  /** The visible text, by visible rank. */
  #content = new Rope();
  /** Ordered and apart by more than `NEAR`. */
  #stretches: Stretch[] = [];

  constructor(container: number) {
    this.order = new Order(container);
    this.view = new View(container);
  }

  clone(): Text {
    const out = new Text(this.order.container);
    out.order = this.order.clone();
    out.view = this.view.clone();
    out.overrides = [...this.overrides];
    out.marks = [...this.marks];
    out.#content = this.#content.clone();
    out.#stretches = this.#stretches.map((stretch) => ({ ...stretch }));
    return out;
  }

  /** The text it renders: a whole-value read. */
  render(): string {
    return this.#content.toString();
  }

  /** The text's view root, `H(root, 0x01 ‖ tree(L))`. */
  root(hashes: Hashes): Uint8Array {
    this.project();
    const tree = this.view.digest(hashes);
    return Digest.root(new Grammar().byte(TEXT).raw(tree));
  }

  /** Mark visible ranks `at..at + removed` replaced by `inserted` scalars. */
  #touch(at: number, removed: number, inserted: number): void {
    const end = at + removed;
    const shift = inserted - removed;
    const stretches = this.#stretches;
    let first = 0;
    let high = stretches.length;
    while (first < high) {
      const middle = (first + high) >>> 1;
      if ((stretches[middle] as Stretch).hi + NEAR < at) first = middle + 1;
      else high = middle;
    }
    let last = first;
    const joined: Stretch = { lo: at, hi: end, delta: 0 };
    for (;;) {
      const stretch = stretches[last];
      if (stretch === undefined || stretch.lo > end + NEAR) break;
      joined.lo = Math.min(joined.lo, stretch.lo);
      joined.hi = Math.max(joined.hi, stretch.hi);
      joined.delta += stretch.delta;
      last += 1;
    }
    joined.hi = Math.max(joined.hi + shift, 0);
    joined.delta += shift;
    for (let index = last; index < stretches.length; index++) {
      const stretch = stretches[index] as Stretch;
      stretch.lo = Math.max(stretch.lo + shift, 0);
      stretch.hi = Math.max(stretch.hi + shift, 0);
    }
    stretches.splice(first, last - first, joined);
  }

  /**
   * Regenerate the view over every stretch the order changed since: its canonical leaves, from the
   * order's text, and the pages over them.
   */
  project(): void {
    if (this.#stretches.length === 0) return;
    const stretches = this.#stretches;
    this.#stretches = [];
    let left = 0;
    for (const stretch of stretches) left += stretch.delta;
    for (let index = stretches.length - 1; index >= 0; index--) {
      const stretch = stretches[index] as Stretch;
      left -= stretch.delta;
      const low = Math.max(stretch.lo - left, 0);
      const high = Math.max(stretch.hi - stretch.lo - stretch.delta, 0) + low;
      this.#reproject(low, high, left, stretch.delta);
    }
  }

  /**
   * Replace the view's leaves around its ranks `low..high`, which the order now holds `delta`
   * scalars more of, by the order's text there; `left` is what the stretches before it shifted the
   * view by.
   */
  #reproject(low: number, high: number, left: number, delta: number): void {
    const view = this.view;
    const total = view.weight;
    const count = view.leaves;
    let first = 0;
    let last = 0;
    if (count > 0) {
      first = low > 0 ? (view.locate(low - 1)?.[0] ?? 0) : 0;
      last = high < total ? (view.locate(high)?.[0] ?? count - 1) : count - 1;
    }
    const from = count === 0 ? 0 : Math.max(first - 1, 0);
    const to = count === 0 ? 0 : Math.min(last + 2, count);
    // The leaves strictly between the one before the stretch and the one at its end hold only what
    // it replaced: they leave whole, never read.
    const skips = last > first + 1;
    const [before, held] = view.span(from, skips ? first + 1 : to);
    const kept = held.length;
    let end = before;
    for (const leaf of held) end += leaf.weight;
    if (skips) {
      const [after, right] = view.span(last, to);
      end = after;
      for (const leaf of right) {
        end += leaf.weight;
        held.push(leaf);
      }
    }
    const start = Math.max(before + left, 0);
    const stop = Math.max(end + left + delta, 0);
    let rest = this.#content.slice(start, stop);
    const pieces: Piece[] = [];
    this.order.pieces(start, stop, (id, len) => {
      const cut = unit(rest, len);
      pieces.push(new Piece(id, rest.slice(0, cut)));
      rest = rest.slice(cut);
    });
    const leaves = Piece.leaves(pieces);
    // Leaves the stretch left as they were keep their place: only the changed ones are replaced.
    const right = held.length - kept;
    const leading = Math.min(skips ? kept : held.length, held.length, leaves.length);
    let beforeEdit = 0;
    while (beforeEdit < leading && sameLeaf(held[beforeEdit] as Leaf, leaves[beforeEdit] as Leaf))
      beforeEdit += 1;
    const trailing = Math.min(
      skips ? right : held.length,
      held.length - beforeEdit,
      leaves.length - beforeEdit,
    );
    let afterEdit = 0;
    while (
      afterEdit < trailing &&
      sameLeaf(
        held[held.length - 1 - afterEdit] as Leaf,
        leaves[leaves.length - 1 - afterEdit] as Leaf,
      )
    )
      afterEdit += 1;
    view.replace(
      from + beforeEdit,
      to - afterEdit,
      leaves.slice(beforeEdit, leaves.length - afterEdit),
    );
  }

  /** Write the order's and the view's nodes changed since as pages: the version's tops. */
  persist(nodes: Nodes, hashes: Hashes): Roots {
    this.project();
    return { order: this.order.persist(nodes), view: this.view.persist(nodes, hashes) };
  }

  /** The text a version's tops name, read whole from its pages, with the container's overrides and marks. */
  static open(
    container: number,
    nodes: Nodes,
    roots: Roots,
    overrides: Override[],
    marks: Mark[],
  ): Text {
    const text = new Text(container);
    text.order = Order.open(container, nodes, roots.order);
    text.view = View.open(container, nodes, roots.view);
    text.overrides = overrides;
    text.marks = marks;
    for (const leaf of text.view.all()) {
      const piece = Piece.decode(leaf);
      text.#content.insert(text.#content.length, piece.text, leaf.weight);
    }
    return text;
  }

  /**
   * Apply another writer's canonical op: an insert right after its left, a delete interval. `owner`
   * is the writer a Head entry was written for, whose own its items are.
   */
  apply(op: TextOp, tag: Tag, owner: Writer | undefined): void {
    if (op.kind === "delete") {
      const [low, high] = this.#ends(op.interval.first, op.interval.last);
      this.#delete(low, high, tag);
      return;
    }
    let spot: Spot | undefined;
    if (op.left !== undefined) {
      spot = this.order.locate(op.left);
      if (spot === undefined)
        throw new EmbeddedInvariantError("sequence: an insert after an id the text does not hold");
      if (!spot.run.visible)
        throw new EmbeddedInvariantError("sequence: an insert after a scalar that does not render");
    }
    const depth = spot === undefined ? 0 : spot.depth + 1;
    const rank = spot === undefined ? 0 : spot.visible + 1;
    const len = scalars(op.text);
    const run = new Run(op.first, len, op.left, depth, tag);
    if (owner !== undefined && !owner.equals(op.first.writer)) run.held().owner = owner;
    this.order.insertAfter(spot, run);
    this.#content.insert(rank, op.text, len);
    this.#touch(rank, 0, len);
  }

  #ends(first: Id, last: Id): readonly [Spot, Spot] {
    const low = this.order.locate(first);
    const high = this.order.locate(last);
    if (low === undefined || high === undefined)
      throw new EmbeddedInvariantError("sequence: a delete of an id the text does not hold");
    return [low, high];
  }

  /** Take out the items from `low` through `high`, two reads of this version. */
  #delete(low: Spot, high: Spot, tag: Tag): readonly [number, number] {
    const from = low.visible;
    const to = high.visible + (high.run.visible ? 1 : 0);
    if (!low.run.visible || !high.run.visible || to <= from)
      throw new EmbeddedInvariantError("sequence: a delete interval whose ends do not render");
    this.order.tag(low.total, high.total + 1, new Lazy(tag));
    this.#content.remove(from, to);
    this.#touch(from, to - from, 0);
    return [from, to - from];
  }

  /**
   * Place a record's edit on `placing.writer`'s branch at the head (or on a `B` it folds into): the
   * canonical ops it becomes, numbered on from `op.next`.
   */
  place(edit: TextEdit, placing: Placing, op: { next: number }): Placed[] {
    if (edit.kind === "delete") {
      const ends = this.#ends(edit.range.first, edit.range.last);
      return this.#select(edit.range, ends, placing, op);
    }
    const frame = Frame.of(this.order, placing.writer, this.overrides);
    const spot = (id: Id | undefined): Spot | undefined => {
      if (id === undefined) return undefined;
      const found = this.order.locate(id);
      if (found === undefined)
        throw new EmbeddedInvariantError("sequence: an origin the order does not hold");
      return found;
    };
    const left = spot(edit.left);
    const right = spot(edit.right);
    return this.#insert(frame, left, right, edit.first, edit.text, placing, op);
  }

  /**
   * Place an insert whose origins stand at `left` and `right`: the cursors a read of this version
   * took, which integration and the insert both work from.
   */
  #insert(
    frame: Frame,
    left: Spot | undefined,
    right: Spot | undefined,
    first: Id,
    text: string,
    placing: Placing,
    op: { next: number },
  ): Placed[] {
    const placement = new Integrate(this.order, frame, placing.base).place(left, right);
    const tag = new Tag(placing.seq, op.next);
    op.next += 1;
    const len = scalars(text);
    const canon = placement.cursor?.id;
    const run = new Run(first, len, canon, placement.depth, tag);
    if (placing.own && !first.writer.equals(placing.writer)) run.held().owner = placing.writer;
    if (placing.own && !same(placement.pred, canon)) {
      const under: Under =
        placement.pred === undefined ? { kind: "start" } : { kind: "after", id: placement.pred };
      run.held().under = under;
      this.overrides.push({ writer: placing.writer, first, under, placed: tag });
    }
    const under = run.under;
    const at = placement.cursor === undefined ? 0 : placement.cursor.total + 1;
    this.order.insertAfter(placement.cursor, run);
    this.#content.insert(placement.rank, text, len);
    this.#touch(placement.rank, 0, len);
    if (placing.names)
      this.#name(at, len, placement.rank, [left?.id, right?.id], under, placing.seq);
    return [{ op: { kind: "insert", left: canon, first, text }, rank: placement.rank, len }];
  }

  /** A delete's range, its ends standing at `ends`, expanded into the intervals it takes out here. */
  #select(
    range: Range,
    ends: readonly [Spot, Spot],
    placing: Placing,
    op: { next: number },
  ): Placed[] {
    const frame = Frame.of(this.order, placing.writer, this.overrides);
    const resolve = new Resolve(this.order, placing.writer, placing.base);
    const passed = placing.own ? resolve.passed(frame, ends[0], ends[1]) : [];
    const intervals = resolve.intervals(frame, ends[0], ends[1]);
    if (passed.length > 0) {
      const writer = placing.writer;
      const seq = placing.seq;
      for (const [from, to] of passed)
        this.order.update(from, to, (run) => {
          const extra = run.held();
          extra.authored = [...extra.authored, [writer, seq]];
        });
      this.marks.push({ writer, seq, first: range.first, last: range.last });
    }
    const out: Placed[] = [];
    let held = passed.length === 0 && intervals.length === 1 ? ends : undefined;
    for (const interval of intervals) {
      const tag = new Tag(placing.seq, op.next);
      op.next += 1;
      // The range's own ends stand where the read found them until a write moves them.
      const read = held;
      held = undefined;
      const [low, high] =
        read !== undefined && read[0].id.equals(interval.first) && read[1].id.equals(interval.last)
          ? read
          : this.#ends(interval.first, interval.last);
      const [rank, len] = this.#delete(low, high, tag);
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
    at: number,
    len: number,
    rank: number,
    origins: readonly (Id | undefined)[],
    under: Under | undefined,
    seq: number,
  ): void {
    const raise = new Lazy(undefined, undefined, seq);
    const gap = at + len;
    const next = this.order.seekVisible(rank + len)?.total ?? this.order.total;
    if (next > gap) this.order.tag(gap, next, raise);
    const named: Id[] = [];
    for (const id of origins) if (id !== undefined) named.push(id);
    if (under?.kind === "after") named.push(under.id);
    for (const id of named) {
      const spot = this.order.locate(id);
      if (spot !== undefined) this.order.tag(spot.total, spot.total + 1, raise);
    }
  }

  /**
   * Resolve a record's positional changes on this `B` (its writer's branch at `base`, its in-flight
   * records folded), applying each as it goes: the record's edits.
   */
  resolve(changes: readonly Change[], placing: Placing, mint: Mint): TextEdit[] {
    const out: TextEdit[] = [];
    const op = { next: 0 };
    changes.forEach((change, index) => {
      if (change.kind === "insert") {
        if (change.text === "") return;
        const frame = Frame.of(this.order, placing.writer, this.overrides);
        const [left, right] = new Resolve(this.order, placing.writer, placing.base).gap(
          frame,
          change.rank,
        );
        const first = mint.take(scalars(change.text));
        this.#insert(frame, left, right, first, change.text, placing, op);
        out.push({ kind: "insert", left: left?.id, right: right?.id, first, text: change.text });
      } else if (change.kind === "delete") {
        if (change.len === 0) return;
        const ends = new Resolve(this.order, placing.writer, placing.base).range(
          change.rank,
          change.len,
        );
        const range = { first: ends[0].id, last: ends[1].id, frame: index };
        this.#select(range, ends, placing, op);
        out.push({ kind: "delete", range });
      } else throw new EmbeddedInvalidArgumentError("a change a text does not take");
    });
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
