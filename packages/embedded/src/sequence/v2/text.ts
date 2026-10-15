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
 * Placement changes the order and splices the view at the leaves it touched; the view is hashed
 * when a root is read or the trees persist. `crates/sequence/src/v2/text.rs` is the same, but
 * keeps the visible text in a rope beside the view and projects it into the view's leaves only
 * when a root is read: the leaves, pages and roots are one function of the visible text.
 */
import type { Value } from "convex/values";

import type { Hasher } from "../../lib/digest";
import { EmbeddedInvalidArgumentError, EmbeddedInvariantError } from "../../lib/error";
import type { Reader } from "../../lib/reader";
import type { Writer as Bytes } from "../../lib/writer";
import { Digest, Grammar, RICH, TEXT } from "../digest";
import { ID, Id, type Writer } from "../id";
import type { Change } from "../op";
import { Values } from "../values";
import { Codec } from "./codec";
import { Collect } from "./collect";
import { Frame, type Override } from "./frame";
import { Integrate } from "./integrate";
import { MarkEdit, MarkOp, Marks } from "./marks";
import type { Mint } from "./mint";
import type { EditForm, OpForm } from "./ops";
import { type Child, Order, type Spot } from "./order";
import { type Interval, type Range, Resolve } from "./resolve";
import { Run } from "./run";
import type { Key, Locator, Nodes, Page, Position } from "./store";
import { Lazy } from "./summary";
import { Tag, type Under } from "./tag";
import { type Hashes, type Item, type Leaf, View } from "./view";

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
  readonly op: OpForm;
  readonly rank: number;
  readonly len: number;
}

/**
 * How an edit is placed: on whose branch, against what base, at what seq, whether the edit is that
 * writer's own (so it leaves overrides and FIX 4 marks), and whether its placement raises the
 * `named` watermark (only where collection reads it). `pin` is the record's floor: the lowest base
 * among its writer's records pending when it was authored, itself included. Its branch holds only
 * the writer's overrides placed past it, so the branch a record is resolved and placed on is a
 * function of the record, whichever side reads it and however each side's expiry (by the
 * replica's pin, never above a pending record's floor) has run (§3.5).
 */
export interface Placing {
  readonly writer: Writer;
  readonly base: number;
  readonly pin: number;
  readonly seq: number;
  readonly own: boolean;
  readonly names: boolean;
}

/** A delete expanded at the head: the runs its FIX 4 marks covered and its intervals, in order. */
interface Selection {
  readonly passed: number;
  readonly intervals: Interval[];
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

/**
 * Id-consecutive scalars, and a leaf of them, `0x01 ‖ scalar(first) ‖ u16be(n) ‖ lp(utf8)`: its
 * key, bytes and level made when first read, the level taken from the leaf it replaces when that
 * one starts at the same scalar.
 */
class Chars implements Leaf {
  #key: Uint8Array | undefined;
  #bytes: Uint8Array | undefined;
  #level: number | undefined;

  constructor(
    readonly first: Id,
    readonly text: string,
    readonly weight: number,
    key?: Uint8Array,
    level?: number,
  ) {
    this.#key = key;
    this.#level = level;
  }

  get key(): Uint8Array {
    this.#key ??= this.first.bytes;
    return this.#key;
  }

  get bytes(): Uint8Array {
    this.#bytes ??= new Grammar(ID + 7 + this.text.length * 3)
      .byte(TEXT)
      .raw(this.key)
      .u16(Math.min(this.weight, 0xffff))
      .lp(Values.utf8(this.text)).bytes;
    return this.#bytes;
  }

  level(hasher: Hasher): number {
    this.#level ??= Digest.level(this.key, hasher);
    return this.#level;
  }

  /** The UTF-16 offset of scalar `at`. */
  unit(at: number): number {
    const text = this.text;
    if (text.length === this.weight) return at;
    let seen = 0;
    let offset = 0;
    while (seen < at && offset < text.length) {
      const code = text.charCodeAt(offset);
      offset += code >= 0xd800 && code <= 0xdbff && offset + 1 < text.length ? 2 : 1;
      seen += 1;
    }
    return offset;
  }

  /** Scalars `from..to`, as a piece of their own. */
  slice(from: number, to: number): Chars {
    return new Chars(
      from === 0 ? this.first : this.first.add(from),
      this.text.slice(this.unit(from), this.unit(to)),
      to - from,
    );
  }

  /** Whether the two hold the same scalars: one leaf's bytes. */
  same(other: Chars): boolean {
    return this.text === other.text && this.first.equals(other.first);
  }

  /** A view leaf's scalars. */
  static of(this: void, leaf: Leaf): Chars {
    if (leaf instanceof Chars) return leaf;
    const first = Id.decode(leaf.bytes.subarray(1, ID + 1));
    if (first === undefined)
      throw new EmbeddedInvariantError("sequence: a text leaf with no first id");
    return new Chars(first, decoder.decode(leaf.bytes.subarray(ID + 7)), leaf.weight, leaf.key);
  }

  /** `pieces` with `remove` scalars at `at` taken out and `insert` put there. */
  static edit(
    pieces: readonly Chars[],
    at: number,
    remove: number,
    insertion: Chars | undefined,
  ): Chars[] {
    const end = at + remove;
    const out: Chars[] = [];
    let seen = 0;
    let insert = insertion;
    for (const piece of pieces) {
      const len = piece.weight;
      const low = Math.min(Math.max(at, seen), seen + len) - seen;
      const high = Math.min(Math.max(end, seen), seen + len) - seen;
      if (low > 0) out.push(low === len ? piece : piece.slice(0, low));
      if (at < seen + len && insert !== undefined) {
        out.push(insert);
        insert = undefined;
      }
      if (high < len) out.push(high === 0 ? piece : piece.slice(high, len));
      seen += len;
    }
    if (insert !== undefined) out.push(insert);
    return out;
  }

  /**
   * The pieces joined where id-consecutive and cut into leaves at clocks that are multiples of 256;
   * a leaf starting where one of `held` does takes its level.
   */
  static leaves(pieces: readonly Chars[], held: readonly Chars[]): Chars[] {
    const out: Chars[] = [];
    let start: Id | undefined;
    let len = 0;
    let text = "";
    for (const piece of pieces) {
      const writer = piece.first.writer;
      let clock = piece.first.clock;
      let offset = 0;
      while (offset < piece.weight) {
        const joins =
          start !== undefined &&
          clock % LEAF !== 0 &&
          start.clock + len === clock &&
          start.writer.equals(writer);
        if (!joins) {
          if (start !== undefined) out.push(Chars.#close(start, text, len, held));
          start = offset === 0 ? piece.first : new Id(writer, clock);
          len = 0;
          text = "";
        }
        const taken = Math.min(LEAF - (clock % LEAF), piece.weight - offset);
        text +=
          offset === 0 && taken === piece.weight
            ? piece.text
            : piece.text.slice(piece.unit(offset), piece.unit(offset + taken));
        len += taken;
        offset += taken;
        clock += taken;
      }
    }
    if (start !== undefined) out.push(Chars.#close(start, text, len, held));
    return out;
  }

  /** The leaf `first..` of `text`: the held one when it is that leaf, else one taking its level. */
  static #close(first: Id, text: string, len: number, held: readonly Chars[]): Chars {
    for (const twin of held)
      if (twin.first.equals(first))
        return twin.text === text ? twin : new Chars(first, text, len, twin.key, twin.#level);
    return new Chars(first, text, len);
  }
}

/** A version's tops as persisted: the order's, the view's and a rich text's mark view's. */
export interface Roots {
  readonly order: Child | undefined;
  readonly view: Item | undefined;
  readonly marks: Item | undefined;
}

export class Text {
  order: Order;
  view: View;
  overrides: Override[] = [];
  marks: Mark[] = [];
  /** A rich text's marks (§4.2); none for a plain text. */
  rich: Marks | undefined;

  constructor(container: number, locator?: Locator) {
    this.order = new Order(container, locator);
    this.view = new View(container);
  }

  /** A rich text: a text with its marks. */
  static rich(this: void, container: number, locator?: Locator): Text {
    const text = new Text(container, locator);
    text.rich = Marks.empty(container);
    return text;
  }

  clone(): Text {
    const out = new Text(this.order.container);
    out.order = this.order.clone();
    out.view = this.view.clone();
    out.overrides = [...this.overrides];
    out.marks = [...this.marks];
    out.rich = this.rich?.clone();
    return out;
  }

  /** The text it renders: a whole-value read of the view. */
  render(): string {
    let out = "";
    for (const leaf of this.view.all()) out += Chars.of(leaf).text;
    return out;
  }

  /**
   * The value it renders: a plain text's string, or a rich text's `{ marks, text }`, its marks
   * `{ from, key, to, value }` by `from`, then key.
   */
  value(): Value {
    const text = this.render();
    const rich = this.rich;
    if (rich === undefined) return text;
    const marks = rich
      .render(this.order)
      .map(([from, to, key, value]) => ({ from, key, to, value }));
    return { marks, text };
  }

  /**
   * The text's view root: `H(root, 0x01 ‖ tree(L))`, or a rich text's
   * `H(root, 0x02 ‖ tree(L) ‖ tree(marks))`.
   */
  root(hashes: Hashes): Uint8Array {
    const tree = this.view.digest(hashes);
    const rich = this.rich;
    if (rich === undefined) return Digest.root(new Grammar().byte(TEXT).raw(tree));
    return Digest.root(new Grammar().byte(RICH).raw(tree).raw(rich.view.digest(hashes)));
  }

  /**
   * Splice the view at visible scalar `at`: `remove` scalars out, then `insert` in. Only the leaves
   * around the edit are read and only those it changed are replaced.
   */
  #splice(at: number, remove: number, insert: Chars | undefined): void {
    const view = this.view;
    const total = view.weight;
    const count = view.leaves;
    let low = 0;
    let high = 0;
    if (count > 0) {
      low = at > 0 ? (view.locate(at - 1) ?? 0) : 0;
      high = at + remove < total ? (view.locate(at + remove) ?? count - 1) : count - 1;
    }
    const from = count === 0 ? 0 : Math.max(low - 1, 0);
    const to = count === 0 ? 0 : Math.min(high + 2, count);
    // The leaves strictly between the one before the edit and the one at its end hold only scalars
    // it removes: they leave whole, read for their weight alone.
    const skips = high > low + 1;
    const read: Leaf[] = [];
    const before = view.span(from, skips ? low + 1 : to, read);
    const kept = read.length;
    let skipped = 0;
    if (skips) {
      let weight = 0;
      for (const leaf of read) weight += leaf.weight;
      skipped = view.span(high, to, read) - before - weight;
    }
    const held = read.map(Chars.of);
    const leaves = Chars.leaves(Chars.edit(held, at - before, remove - skipped, insert), held);
    // Leaves the edit left as they were keep their place: only the changed ones are replaced.
    const right = held.length - kept;
    const leading = Math.min(skips ? kept : held.length, leaves.length);
    let beforeEdit = 0;
    while (beforeEdit < leading && (held[beforeEdit] as Chars).same(leaves[beforeEdit] as Chars))
      beforeEdit += 1;
    const trailing = Math.min(
      skips ? right : held.length,
      held.length - beforeEdit,
      leaves.length - beforeEdit,
    );
    let afterEdit = 0;
    while (
      afterEdit < trailing &&
      (held[held.length - 1 - afterEdit] as Chars).same(
        leaves[leaves.length - 1 - afterEdit] as Chars,
      )
    )
      afterEdit += 1;
    view.replace(
      from + beforeEdit,
      to - afterEdit,
      beforeEdit === 0 && afterEdit === 0
        ? leaves
        : leaves.slice(beforeEdit, leaves.length - afterEdit),
    );
  }

  /** Write the order's and the view's nodes changed since as pages: the version's tops. */
  persist(nodes: Nodes, hashes: Hashes): Roots {
    return {
      order: this.order.persist(nodes),
      view: this.view.persist(nodes, hashes),
      marks: this.rich?.view.persist(nodes, hashes),
    };
  }

  /**
   * The text a version's tops name, with the container's overrides and marks: every page unloaded
   * until a read steps into it, `locator` placing the ids no loaded order leaf holds; with `rich`,
   * its mark view too.
   */
  static open(
    container: number,
    roots: Roots,
    overrides: Override[],
    marks: Mark[],
    rich: boolean,
    locator?: Locator,
  ): Text {
    const text = new Text(container);
    text.order = Order.open(container, roots.order, locator);
    text.view = View.open(container, roots.view);
    text.overrides = overrides;
    text.marks = marks;
    if (rich) text.rich = Marks.open(View.open(container, roots.marks, "marks"));
    return text;
  }

  /** Fill the unloaded page at `key`'s position, of any of its trees, with its row. */
  load(page: Page, key: Key): void {
    if (page.tree === "order") this.order.load(page, key);
    else if (key.position.tree === "marks") this.rich?.view.load(page, key);
    else this.view.load(page, key);
  }

  /**
   * A reclaim (§3.5): the fresh writer `to` takes `from`'s frame. Its overrides and FIX 4 marks
   * become `to`'s, and every run `from` owns is owned by `to`: a moved record's `B` folds `from`'s
   * records placed past its base, which stand on bases of their own, as far back as the writer's
   * first, so no seq bounds the runs it must read as its own. A reclaim is rare, and this walks the
   * order once.
   */
  reattribute(from: Writer, to: Writer): void {
    this.overrides = this.overrides.map((held) =>
      held.writer.equals(from) ? { ...held, writer: to } : held,
    );
    const moved: Mark[] = [];
    this.marks = this.marks.map((mark) => {
      if (!mark.writer.equals(from)) return mark;
      moved.push(mark);
      return { ...mark, writer: to };
    });
    for (const mark of moved) {
      const low = this.order.locate(mark.first);
      const high = this.order.locate(mark.last);
      if (low !== undefined && high !== undefined)
        this.order.update(low.total, high.total + 1, (run) => {
          const extra = run.extra;
          if (extra !== undefined)
            extra.authored = extra.authored.map((held): readonly [Writer, number] =>
              held[0].equals(from) && held[1] === mark.seq ? [to, held[1]] : held,
            );
        });
    }
    const total = this.order.total;
    let at = 0;
    for (;;) {
      const found = this.order.find(
        at,
        total,
        () => true,
        (run) => run.author.equals(from),
        false,
      );
      if (found === undefined) break;
      const spot = this.order.seek(found);
      if (spot === undefined)
        throw new EmbeddedInvariantError("sequence: a found run past the order");
      const end = found + spot.run.len - spot.offset;
      this.order.update(found, end, (run) => {
        if (run.first.writer.equals(to)) {
          if (run.extra !== undefined) run.extra.owner = undefined;
        } else run.held().owner = to;
        run.settle();
      });
      at = end;
    }
  }

  /** Whether either tree holds the page at `position` loaded. */
  knows(position: Position): boolean {
    if (position.tree === "order") return this.order.knows(position);
    if (position.tree === "marks") return this.rich?.view.knows(position) ?? false;
    return this.view.knows(position);
  }

  /**
   * Apply another writer's canonical op: an insert right after its left, a delete interval, a mark
   * over an interval, a drop. `owner` is the writer a Head entry was written for, whose own its
   * items are.
   */
  apply(form: OpForm, tag: Tag, owner: Writer | undefined): void {
    if (form.kind === "mark") {
      this.#mark(form.op.interval, form.op.key, form.op.value);
      return;
    }
    if (form.kind === "drop") {
      for (const [first, len] of form.runs) this.dropIds(first, len, tag.seq);
      return;
    }
    if (form.kind !== "text")
      throw new EmbeddedInvariantError("sequence: an op a text does not hold");
    const op = form.op;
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
    const cut = this.rich?.inserting(this.order, rank) ?? [];
    this.order.insertAfter(spot, run);
    this.rich?.inserted(this.order, rank, len, cut);
    this.#splice(rank, 0, new Chars(op.first, op.text, len));
    // The left is the run's parent, which any branch reads as its left origin, so its `named`
    // rises to the placement, as the sequencer's raise did (§8.3).
    if (op.left !== undefined) {
      const left = this.order.locate(op.left);
      if (left !== undefined)
        this.order.tag(left.total, left.total + 1, new Lazy(undefined, undefined, tag.seq));
    }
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
    const lifted = this.rich?.removing(this.order, from, to);
    this.order.tag(low.total, high.total + 1, new Lazy(tag));
    if (lifted !== undefined) this.rich?.removed(this.order, from, to, lifted);
    this.#splice(from, to - from, undefined);
    return [from, to - from];
  }

  /**
   * Drop ids `first..first + len` at `seq`: out of every view standing past it. They are
   * consecutive in the order that dropped them, which may have purged runs between them that this
   * order still holds, so each stretch of them this order holds together drops alone.
   */
  dropIds(first: Id, len: number, seq: number): void {
    let at = 0;
    while (at < len) {
      const id = first.add(at);
      const spot = this.order.locate(id);
      if (spot === undefined)
        throw new EmbeddedInvariantError("sequence: a drop of an id the text does not hold");
      const count = Math.min(spot.run.len - spot.offset, len - at);
      Collect.drop(this.order, id, count, seq);
      at += count;
    }
  }

  /** Mark the visible scalars `interval` names with `value` under `key`. */
  #mark(interval: Interval, key: string, value: Value | undefined): void {
    const [low, high] = this.#ends(interval.first, interval.last);
    if (!low.run.visible || !high.run.visible || high.visible < low.visible)
      throw new EmbeddedInvariantError("sequence: a mark interval whose ends do not render");
    const rich = this.rich;
    if (rich === undefined) throw new EmbeddedInvariantError("sequence: a mark on a plain text");
    rich.assign(this.order, low.visible, high.visible + 1, key, value);
  }

  /**
   * Place a record's edit on `placing.writer`'s branch at the head (or on a `B` it folds into): the
   * canonical ops it becomes, numbered on from `op.next`.
   */
  place(form: EditForm, placing: Placing, op: { next: number }): Placed[] {
    if (form.kind === "mark") {
      const ends = this.#ends(form.edit.range.first, form.edit.range.last);
      return this.#marking(form.edit, ends, placing, op);
    }
    if (form.kind !== "text")
      throw new EmbeddedInvariantError("sequence: an edit a text does not take");
    const edit = form.edit;
    if (edit.kind === "delete") {
      const ends = this.#ends(edit.range.first, edit.range.last);
      return this.#select(edit.range, ends, placing, op);
    }
    const frame = Frame.standing(this.order, placing.writer, this.overrides, placing.pin);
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
    const cut = this.rich?.inserting(this.order, placement.rank) ?? [];
    this.order.insertAfter(placement.cursor, run);
    this.rich?.inserted(this.order, placement.rank, len, cut);
    this.#splice(placement.rank, 0, new Chars(first, text, len));
    if (placing.names)
      this.#name(at, len, placement.rank, [left?.id, right?.id], under, placing.seq);
    return [
      {
        op: { kind: "text", op: { kind: "insert", left: canon, first, text } },
        rank: placement.rank,
        len,
      },
    ];
  }

  /**
   * A mark's range, its ends standing at `ends`, expanded into the intervals it covers here: the
   * scalars between its ends its record knew that still render.
   */
  #marking(
    edit: MarkEdit,
    ends: readonly [Spot, Spot],
    placing: Placing,
    op: { next: number },
  ): Placed[] {
    const frame = Frame.standing(this.order, placing.writer, this.overrides, placing.pin);
    const intervals = new Resolve(this.order, placing.writer, placing.base).intervals(
      frame,
      ends[0],
      ends[1],
    );
    const out: Placed[] = [];
    for (const interval of intervals) {
      op.next += 1;
      const rank = this.#visible(interval.first);
      const last = this.#visible(interval.last);
      this.#mark(interval, edit.key, edit.value);
      out.push({
        op: { kind: "mark", op: new MarkOp(interval, edit.key, edit.value) },
        rank,
        len: last + 1 - rank,
      });
    }
    return out;
  }

  /** The visible scalars before `id`. */
  #visible(id: Id): number {
    const spot = this.order.locate(id);
    if (spot === undefined)
      throw new EmbeddedInvariantError("sequence: a mark interval the text does not hold");
    return spot.visible;
  }

  /** A delete's range, its ends standing at `ends`, expanded into the intervals it takes out here. */
  #select(
    range: Range,
    ends: readonly [Spot, Spot],
    placing: Placing,
    op: { next: number },
  ): Placed[] {
    const selection = this.#expand(range, ends, placing);
    // The range's own ends stand where the read found them until a write moves them.
    const held = selection.passed === 0 && selection.intervals.length === 1 ? ends : undefined;
    return this.#take(selection.intervals, placing, op, held);
  }

  /**
   * A record's delete expanded at this text into the intervals it takes out (D12): the visible items
   * between its ends that its record knew, split by those it did not; its FIX 4 marks are left as
   * it expands.
   */
  #expand(range: Range, ends: readonly [Spot, Spot], placing: Placing): Selection {
    const frame = Frame.standing(this.order, placing.writer, this.overrides, placing.pin);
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
    return { passed: passed.length, intervals };
  }

  /** Take out `intervals` as canonical deletes numbered on from `op.next`. */
  #take(
    intervals: readonly Interval[],
    placing: Placing,
    op: { next: number },
    ends: readonly [Spot, Spot] | undefined,
  ): Placed[] {
    const out: Placed[] = [];
    let held = ends;
    for (const interval of intervals) {
      const tag = new Tag(placing.seq, op.next);
      op.next += 1;
      const read = held;
      held = undefined;
      const [low, high] =
        read !== undefined && read[0].id.equals(interval.first) && read[1].id.equals(interval.last)
          ? read
          : this.#ends(interval.first, interval.last);
      const [rank, len] = this.#delete(low, high, tag);
      out.push({ op: { kind: "text", op: { kind: "delete", interval } }, rank, len });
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
  resolve(changes: readonly Change[], placing: Placing, mint: Mint): EditForm[] {
    const out: EditForm[] = [];
    const op = { next: 0 };
    for (let index = 0; index < changes.length; index++) {
      const change = changes[index] as Change;
      if (change.kind === "insert") {
        if (change.text === "") continue;
        const frame = Frame.standing(this.order, placing.writer, this.overrides, placing.pin);
        const [left, right] = new Resolve(this.order, placing.writer, placing.base).gap(
          frame,
          change.rank,
        );
        const first = mint.take(scalars(change.text));
        this.#insert(frame, left, right, first, change.text, placing, op);
        out.push({
          kind: "text",
          edit: { kind: "insert", left: left?.id, right: right?.id, first, text: change.text },
        });
      } else if (change.kind === "delete") {
        if (change.len === 0) continue;
        const ends = new Resolve(this.order, placing.writer, placing.base).range(
          change.rank,
          change.len,
        );
        const range = { first: ends[0].id, last: ends[1].id, frame: index };
        this.#select(range, ends, placing, op);
        out.push({ kind: "text", edit: { kind: "delete", range } });
      } else if (change.kind === "mark" && this.rich !== undefined) {
        if (change.to <= change.from) continue;
        const ends = new Resolve(this.order, placing.writer, placing.base).range(
          change.from,
          change.to - change.from,
        );
        const edit = new MarkEdit(
          { first: ends[0].id, last: ends[1].id, frame: index },
          change.key,
          change.value,
        );
        this.#marking(edit, ends, placing, op);
        out.push({ kind: "mark", edit });
      } else throw new EmbeddedInvalidArgumentError("a change a text does not take");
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
