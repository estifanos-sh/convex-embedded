/**
 * A text ({@link Positions}): an order tree of its scalars' placements and a view
 * tree of its visible scalars, leaves `0x01 ‖ scalar(first) ‖ u16be(n) ‖ lp(utf8)` of 1–256
 * id-consecutive scalars cut at every clock that is a multiple of 256.
 *
 * - A record's insert names its left origin and its first id; its delete is a framed range.
 * - The sequencer places an insert by `integrate` on its writer's branch and writes it right after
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
import { ID, Id, Writer } from "../id";
import type { Change } from "../op";
import { Values } from "../values";
import type { Aliases } from "./aliases";
import { Writers } from "./codec";
import { Collect } from "./collect";
import { Frame, type Override } from "./frame";
import { Held, MARK, OVERRIDE } from "./held";
import { FOLD, type Own } from "./integrate";
import { Lane } from "./lane";
import { Marks } from "./marks";
import type { Mint } from "./mint";
import { type EditForm, MarkEdit, MarkOp, type OpForm, scalars } from "./ops";
import { type Child, Order, type Spot } from "./order";
import { type Interval, type Range, Resolve } from "./resolve";
import { Run } from "./run";
import type { Key, Locator, Nodes, Page, Position } from "./store";
import { Lazy } from "./summary";
import { Tag } from "./tag";
import { type Hashes, type Item, type Leaf, View } from "./view";
import type { Purge as PurgeLaw } from "../../../../../docs/spec/fields/drops.yaml";
import type { Aliases as AliasesLaw } from "../../../../../docs/spec/sync/reclaim.yaml";
import type { Expiry, Positions } from "../../../../../docs/spec/fields/conflicts.yaml";

const decoder = new TextDecoder("utf-8", { fatal: true });

/** A scalar run a leaf holds at most, and the clocks leaves are cut at. */
export const LEAF = 256;

/**
 * A canonical op and where it applied: the visible scalars before it and the scalars it inserted or
 * took out.
 */
export interface Placed {
  readonly op: OpForm;
  readonly rank: number;
  readonly len: number;
  /** Order-tree nodes its placement's descents stepped onto: its cost, for the cost report. */
  readonly visits: number;
}

/**
 * How an edit is placed: on whose branch, against what base, at what seq, whether the edit is that
 * writer's own (so it leaves overrides and own-authored-delete marks), and whether its placement
 * raises the `named` watermark (only where collection reads it). `pin` is the record's floor: the
 * lowest base among its writer's records pending when it was authored, itself included. Its branch
 * holds only the writer's overrides placed past it, so the branch a record is resolved and placed
 * on is a function of the record, whichever side reads it and however each side's expiry (by the
 * replica's pin, never above a pending record's floor) has run ({@link Expiry}).
 */
export interface Placing {
  readonly writer: Writer;
  readonly base: number;
  readonly pin: number;
  readonly seq: number;
  readonly own: boolean;
  readonly names: boolean;
}

/** An own-authored-delete mark as the container's index holds it, for expiry. */
export interface Mark {
  readonly writer: Writer;
  readonly seq: number;
  readonly first: Id;
  readonly last: Id;
}

/** A sequence's overrides and own-authored-delete marks. */
export type Lists = readonly [readonly Override[], readonly Mark[]];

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
    // Id-consecutive pieces join, as their leaves would: a run typed in place stays one piece.
    const push = (piece: Chars) => {
      const last = out.at(-1);
      if (
        last !== undefined &&
        last.first.clock + last.weight === piece.first.clock &&
        last.first.writer.equals(piece.first.writer)
      )
        out[out.length - 1] = new Chars(
          last.first,
          last.text + piece.text,
          last.weight + piece.weight,
        );
      else out.push(piece);
    };
    let seen = 0;
    let insert = insertion;
    for (const piece of pieces) {
      const len = piece.weight;
      const low = Math.min(Math.max(at, seen), seen + len) - seen;
      const high = Math.min(Math.max(end, seen), seen + len) - seen;
      if (low > 0) push(low === len ? piece : piece.slice(0, low));
      if (at < seen + len && insert !== undefined) {
        push(insert);
        insert = undefined;
      }
      if (high < len) push(high === 0 ? piece : piece.slice(high, len));
      seen += len;
    }
    if (insert !== undefined) push(insert);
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

/** A version's tops as persisted: the order's, the view's, and a rich text's mark view's and starts'. */
export interface Roots {
  readonly order: Child | undefined;
  readonly view: Item | undefined;
  readonly marks: Item | undefined;
  readonly starts: Item | undefined;
  /** The field's reclaims (`Aliases`), which every author in its order is read through. */
  readonly aliases: Aliases;
  /** `Order.own`. */
  readonly own: Held<Own>;
}

/**
 * The view's leaves around the latest edits, read once and edited in memory: `held` the leaves
 * `from..to` read (those before `kept` and the rest after the leaves a delete took out whole),
 * `pieces` their scalars now, from visible rank `before`. The view takes them back, cut into
 * leaves, when it is next read; an edit strictly inside them (a scalar of theirs before it and
 * after it, or the text's end) moves no leaf boundary outside them.
 */
interface Window {
  readonly from: number;
  readonly to: number;
  readonly before: number;
  readonly held: readonly Chars[];
  readonly kept: number;
  readonly skips: boolean;
  readonly pieces: readonly Chars[];
  readonly weight: number;
  readonly first: boolean;
  readonly last: boolean;
}

export class Text {
  order: Order;
  #view: View;
  #window: Window | undefined;
  overrides = new Held(OVERRIDE);
  marks = new Held(MARK);
  /** A rich text's marks; none for a plain text. */
  rich: Marks | undefined;

  constructor(container: number, locator?: Locator) {
    this.order = new Order(container, locator);
    this.#view = new View(container);
  }

  /** The view tree, holding every edit made so far. */
  get view(): View {
    this.#flush();
    return this.#view;
  }

  set view(view: View) {
    this.#window = undefined;
    this.#view = view;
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
    out.#view = this.#view.clone();
    out.#window = this.#window;
    out.overrides = this.overrides.clone();
    out.marks = this.marks.clone();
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
    const marks = rich.render().map(([from, to, key, value]) => ({ from, key, to, value }));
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
    const held = this.#window;
    if (
      held !== undefined &&
      (held.first ? at >= held.before : at > held.before) &&
      (held.last
        ? at + remove <= held.before + held.weight
        : at + remove < held.before + held.weight)
    ) {
      const pieces = Chars.edit(held.pieces, at - held.before, remove, insert);
      // A window holds at most one run more than the leaves it read, so an edit's cost stays the
      // leaves around it; past that the view takes its edits back.
      if (pieces.length <= held.held.length + 1) {
        const weight = held.weight - remove + (insert?.weight ?? 0);
        this.#window = { ...held, pieces, weight };
        return;
      }
    }
    this.#flush();
    const view = this.#view;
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
    const leaves = read.map(Chars.of);
    const pieces = Chars.edit(leaves, at - before, remove - skipped, insert);
    let weight = 0;
    for (const piece of pieces) weight += piece.weight;
    this.#window = {
      from,
      to,
      before,
      held: leaves,
      kept,
      skips,
      pieces,
      weight,
      first: from === 0,
      last: to === count,
    };
  }

  /** Hand the window's edits to the view: only the leaves they changed are replaced. */
  #flush(): void {
    const window = this.#window;
    if (window === undefined) return;
    this.#window = undefined;
    const { from, to, held, kept, skips } = window;
    const leaves = Chars.leaves(window.pieces, held);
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
    this.#view.replace(
      from + beforeEdit,
      to - afterEdit,
      beforeEdit === 0 && afterEdit === 0
        ? leaves
        : leaves.slice(beforeEdit, leaves.length - afterEdit),
    );
  }

  /** The bytes its trees' level-0 pages encode to, counted until they pass `limit`. */
  content(limit: number): number {
    let total = this.order.content(limit);
    if (total <= limit) total += this.view.content(limit - total);
    if (total <= limit && this.rich !== undefined) total += this.rich.view.content(limit - total);
    if (total <= limit && this.rich !== undefined) total += this.rich.starts.content(limit - total);
    return total;
  }

  /** Forget every row its trees were written in (`Trees.forget`). */
  forget(into: Nodes | undefined): void {
    this.order.forget(into);
    this.view.forget(into);
    this.rich?.view.forget(into);
    this.rich?.starts.forget(into);
  }

  /** Write the order's and the view's nodes changed since as pages: the version's tops. */
  persist(nodes: Nodes, hashes: Hashes): Roots {
    return {
      order: this.order.persist(nodes),
      view: this.view.persist(nodes, hashes),
      marks: this.rich?.view.persist(nodes, hashes),
      starts: this.rich?.starts.persist(nodes, hashes),
      aliases: this.order.aliases,
      own: this.order.own.clone(),
    };
  }

  /**
   * A sequence's overrides and marks as a store keeps them beside its tops: `count (writer id
   * opt(under) tag u64(pin))* count (writer u64(seq) id id)*`, its writers and ids one message's
   * (`Writers`).
   */
  static writeLists(this: void, out: Bytes, [overrides, marks]: Lists): void {
    const ids = new Writers();
    out.count(overrides.length);
    for (const held of overrides) {
      ids.writer(out, held.writer);
      ids.id(out, held.first);
      ids.optId(out, held.under.kind === "after" ? held.under.id : undefined);
      held.placed.write(out);
      out.u64(BigInt(held.pin));
    }
    out.count(marks.length);
    for (const mark of marks) {
      ids.writer(out, mark.writer);
      out.u64(BigInt(mark.seq));
      ids.id(out, mark.first);
      ids.id(out, mark.last);
    }
  }

  /** The overrides and marks `writeLists` wrote. */
  static readLists(this: void, reader: Reader): Lists {
    const ids = new Writers();
    const overrides: Override[] = [];
    for (let count = reader.count(); count > 0; count--) {
      const writer = ids.readWriter(reader);
      const first = ids.readId(reader);
      const after = ids.readOptId(reader);
      overrides.push({
        writer,
        first,
        under: after === undefined ? { kind: "start" } : { kind: "after", id: after },
        placed: Tag.read(reader),
        pin: Number(reader.u64()),
      });
    }
    const marks: Mark[] = [];
    for (let count = reader.count(); count > 0; count--)
      marks.push({
        writer: ids.readWriter(reader),
        seq: Number(reader.u64()),
        first: ids.readId(reader),
        last: ids.readId(reader),
      });
    return [overrides, marks];
  }

  /**
   * The text a version's tops name, with the container's overrides and marks: every page unloaded
   * until a read steps into it, `locator` placing the ids no loaded order leaf holds; with `rich`,
   * its mark view too.
   */
  static open(
    container: number,
    roots: Roots,
    overrides: Iterable<Override>,
    marks: Iterable<Mark>,
    rich: boolean,
    locator?: Locator,
  ): Text {
    const text = new Text(container);
    text.order = Order.open(container, roots.order, locator);
    text.order.aliases = roots.aliases;
    text.order.own = roots.own.clone();
    text.view = View.open(container, roots.view);
    text.overrides = new Held(OVERRIDE, overrides);
    text.marks = new Held(MARK, marks);
    if (rich)
      text.rich = Marks.open(
        View.open(container, roots.marks, "marks"),
        View.open(container, roots.starts, "starts"),
      );
    return text;
  }

  /** Fill the unloaded page at `key`'s position, of any of its trees, with its row. */
  load(page: Page, key: Key): void {
    if (page.tree === "order") this.order.load(page, key);
    else if (key.position.tree === "marks") this.rich?.view.load(page, key);
    else if (key.position.tree === "starts") this.rich?.starts.load(page, key);
    else this.#view.load(page, key);
  }

  /** A reclaim ({@link AliasesLaw}) of this text: `Lane.reclaim`. */
  reclaim(from: Writer, to: Writer): void {
    new Lane(this).reclaim(from, to);
  }

  /** Clear `writer`'s overrides and own-authored-delete marks its pin `pin` has reached. */
  expire(writer: Writer, pin: number): number {
    return new Lane(this).expire(writer, pin);
  }

  /**
   * Purge every dropped run no record standing at or past `pin` can read ({@link PurgeLaw}):
   * whether it purged any.
   */
  purge(pin: number): boolean {
    let at = 0;
    let purged = false;
    for (;;) {
      const found = this.order.purgeable(at, pin, this.overrides);
      if (found === undefined) return purged;
      const [next, ready] = found;
      if (ready === undefined) at = next;
      else {
        Collect.purge(this.order, ready[0], ready[1]);
        purged = true;
      }
    }
  }

  /** Whether either tree holds the page at `position` loaded. */
  knows(position: Position): boolean {
    if (position.tree === "order") return this.order.knows(position);
    if (position.tree === "marks") return this.rich?.view.knows(position) ?? false;
    if (position.tree === "starts") return this.rich?.starts.knows(position) ?? false;
    return this.#view.knows(position);
  }

  /**
   * Apply another writer's canonical op: an insert right after its left, a delete interval, a mark
   * over an interval, a drop. `owner` is the writer a Head entry was written for, whose own its
   * items are ({@link PurgeLaw}).
   */
  apply(form: OpForm, tag: Tag, owner: Writer | undefined): void {
    if (form.kind === "mark") {
      this.#mark(form.op.interval, form.op.key, form.op.value, 0);
      return;
    }
    if (form.kind === "drop") {
      for (const [first, len] of form.runs) Collect.drop(this.order, first, len, tag.seq);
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
    const cut = this.rich?.inserting(rank) ?? [];
    this.order.insertAfter(spot, run);
    this.rich?.inserted(this.order, rank, len, cut);
    this.#splice(rank, 0, new Chars(op.first, op.text, len));
    // The left is the run's parent, which any branch reads as its left origin, so its `named` rises
    // to the placement, as the sequencer's raise did.
    if (op.left !== undefined) {
      const left = this.order.locate(op.left);
      if (left !== undefined)
        this.order.tag(left.total, left.total + 1, new Lazy(undefined, undefined, tag.seq));
    }
  }

  #ends(first: Id, last: Id): readonly [Spot, Spot] {
    return Lane.ends(this.order, first, last);
  }

  /** Take out the items from `low` through `high`, two reads of this version. */
  #delete(low: Spot, high: Spot, tag: Tag): readonly [number, number] {
    const [from, to] = Lane.ranks(low, high);
    const left = this.rich?.removing(this.order, from, to);
    new Lane(this).take(low, high, tag, false);
    if (left !== undefined) this.rich?.removed(this.order, left);
    this.#splice(from, to - from, undefined);
    return [from, to - from];
  }

  /** Mark the visible scalars `interval` names with `value` under `key`, as a fold with its `claim`. */
  #mark(interval: Interval, key: string, value: Value | undefined, claim: number): void {
    const [low, high] = this.#ends(interval.first, interval.last);
    if (!low.run.visible || !high.run.visible || high.visible < low.visible)
      throw new EmbeddedInvariantError("sequence: a mark interval whose ends do not render");
    const rich = this.rich;
    if (rich === undefined) throw new EmbeddedInvariantError("sequence: a mark on a plain text");
    rich.assign(this.order, low.visible, high.visible + 1, key, value, claim);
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
    const frame = new Lane(this).frame(placing);
    const left = edit.left === undefined ? undefined : this.order.locate(edit.left);
    if (edit.left !== undefined && left === undefined)
      throw new EmbeddedInvariantError("sequence: an origin the order does not hold");
    return this.#insert(frame, left, edit.first, edit.text, placing, op);
  }

  /**
   * Place an insert whose left origin stands at `left`: the cursor a read of this version took,
   * which integration and the insert both work from.
   */
  #insert(
    frame: Frame,
    left: Spot | undefined,
    first: Id,
    text: string,
    placing: Placing,
    op: { next: number },
  ): Placed[] {
    const lane = new Lane(this);
    const placement = lane.integrate(frame, left, placing);
    const tag = new Tag(placing.seq, op.next);
    op.next += 1;
    const len = scalars(text);
    const canon = placement.cursor?.id;
    const run = new Run(first, len, canon, placement.depth, tag);
    const cut = this.rich?.inserting(placement.rank) ?? [];
    lane.insert(placement, run, left?.id, placing);
    this.rich?.inserted(this.order, placement.rank, len, cut);
    this.#splice(placement.rank, 0, new Chars(first, text, len));
    return [
      {
        op: { kind: "text", op: { kind: "insert", left: canon, first, text } },
        rank: placement.rank,
        len,
        visits: placement.visits,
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
    const frame = new Lane(this).frame(placing);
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
      this.#mark(interval, edit.key, edit.value, placing.seq >= FOLD ? placing.seq : 0);
      out.push({
        op: { kind: "mark", op: new MarkOp(interval, edit.key, edit.value) },
        rank,
        len: last + 1 - rank,
        visits: 0,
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
    const [intervals, passed] = new Lane(this).select(range, ends, placing);
    // The range's own ends stand where the read found them until a write moves them.
    const held = passed.length === 0 && intervals.length === 1 ? ends : undefined;
    return this.#take(intervals, placing, op, held);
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
      out.push({ op: { kind: "text", op: { kind: "delete", interval } }, rank, len, visits: 0 });
    }
    return out;
  }

  /**
   * Resolve a record's positional changes on this `B` (its writer's branch at `base`, its in-flight
   * records folded), applying each as it goes: the record's edits.
   */
  resolve(changes: readonly Change[], placing: Placing, mint: Mint): EditForm[] {
    const out: EditForm[] = [];
    const op = { next: 0 };
    changes.forEach((change, index) => {
      const form = this.resolveOne(index, change, placing, mint, op);
      if (form !== undefined) out.push(form);
    });
    return out;
  }

  /** Resolve the record's `index`-th change, numbering its ops on from `op.next`. */
  resolveOne(
    index: number,
    change: Change,
    placing: Placing,
    mint: Mint,
    op: { next: number },
  ): EditForm | undefined {
    if (change.kind === "insert") {
      if (change.text === "") return undefined;
      const frame = new Lane(this).frame(placing);
      const left = new Resolve(this.order, placing.writer, placing.base).gap(change.rank);
      const first = mint.take(scalars(change.text));
      this.#insert(frame, left, first, change.text, placing, op);
      return { kind: "text", edit: { kind: "insert", left: left?.id, first, text: change.text } };
    }
    if (change.kind === "delete") {
      if (change.len === 0) return undefined;
      const ends = new Resolve(this.order, placing.writer, placing.base).range(
        change.rank,
        change.len,
      );
      const range = { first: ends[0].id, last: ends[1].id, frame: index };
      this.#select(range, ends, placing, op);
      return { kind: "text", edit: { kind: "delete", range } };
    }
    if (change.kind === "mark" && this.rich !== undefined) {
      if (change.to <= change.from) return undefined;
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
      return { kind: "mark", edit };
    }
    throw new EmbeddedInvalidArgumentError("a change a text does not take");
  }
}
