/**
 * Lists, trees and their moves (docs/laws/conflicts.md, Placements): each sibling list (a list's
 * one, a tree's one per parent node) is an order tree of placements and a view tree of the items
 * they render, `0x03 ‖ item(id) ‖ slot` for a list and `0x04 ‖ item(id) ‖ slot ‖ tree(children)`
 * for a tree node. A placement is keyed by its item's id (a first placement) or by the id its move
 * minted (docs/laws/fields.md), a moved item's placements chained in placement order (`next`) from
 * its first, which names its newest (`latest`). A retraction tags its placements lazily
 * (`retractTag`); a tree node's flag is its newest placement's, and a descendant is retracted only
 * when a law reads it.
 *
 * The sequencer's laws run once a record's edits have placed: an item placed again after it was
 * retracted is taken out, an item a retraction named that a concurrent move placed elsewhere is
 * taken out there, and a moved item keeps its newest placement alone. At the head alone a tree move
 * that closes a cycle is put back where it stood (the cycle law); a `B`'s fold is a view, placed at
 * seqs past `FOLD`, which makes the same repairs and keeps any cycle.
 * `crates/sequence/src/v2/list.rs` is the same.
 */
import type { Value } from "convex/values";

import { EmbeddedInvalidArgumentError, EmbeddedInvariantError } from "../../lib/error";
import type { Reader } from "../../lib/reader";
import type { Writer as Bytes } from "../../lib/writer";
import { Digest, Grammar } from "../digest";
import { Heap } from "../heap";
import { Id, Writer } from "../id";
import { Values } from "../values";
import type { Change } from "../op";
import { Aliases } from "./aliases";
import { Codec } from "./codec";
import { Collect } from "./collect";
import { Held, MARK, OVERRIDE } from "./held";
import { FOLD } from "./integrate";
import { Lane } from "./lane";
import type { Mint } from "./mint";
import { Inline } from "./inline";
import { Ids, Order, type Spot } from "./order";
import { type Interval, type Range, Resolve } from "./resolve";
import { Run } from "./run";
import { Slots } from "./slots";
import { Pages, type Nodes } from "./store";
import { Lazy } from "./summary";
import { Tag } from "./tag";
import type { Placed, Placing, Roots } from "./text";
import { type Hashes, type Leaf, Row, View } from "./view";

export const PLACE = 0x04;
export const RETRACT = 0x05;
export const UNPLACE = 0x06;
export const MOVE = 0x07;

/** A list or tree edit as a record carries it. */
export type ListEdit =
  /** `0x04 opt(parent) opt(leftKey) opt(rightKey) count value*`: items minted in order. */
  | {
      readonly kind: "place";
      readonly parent: Id | undefined;
      readonly left: Id | undefined;
      readonly right: Id | undefined;
      readonly values: readonly Value[];
    }
  /** `0x05 range`: the placements rendering between its ends. */
  | { readonly kind: "retract"; readonly range: Range }
  /**
   * `0x07 item leaves opt(parent) opt(leftKey) opt(rightKey)`: its new placement's key is minted,
   * never written.
   */
  | {
      readonly kind: "move";
      readonly item: Id;
      readonly leaves: Id;
      readonly parent: Id | undefined;
      readonly left: Id | undefined;
      readonly right: Id | undefined;
    };

/**
 * What a placement places: a fresh item and its value (a plain value, or a map item's plain
 * fields), or an existing item, which a move or the cycle law places again.
 */
export type Content =
  | { readonly kind: "value"; readonly value: Value }
  | { readonly kind: "item"; readonly item: Id };

/** A list or tree op as a canonical entry carries it. */
export type ListOp =
  /**
   * `0x04 opt(parent) opt(left) count (key (0x00 value | 0x01 item))*`: right after `left`, each
   * placement keyed by its own key.
   */
  | {
      readonly kind: "place";
      readonly parent: Id | undefined;
      readonly left: Id | undefined;
      readonly items: readonly (readonly [Id, Content])[];
    }
  /** `0x05 interval`: one head interval of a retraction. */
  | { readonly kind: "retract"; readonly interval: Interval }
  /** `0x06 target flags`: a placement taken out. */
  | {
      readonly kind: "unplace";
      readonly target: Id;
      readonly retract: boolean;
      readonly fixup: boolean;
    };

/** Where a moved item stood at the head before its move: its list and the item before it there. */
export type Left = readonly [Id | undefined, Id | undefined] | undefined;

/** Fresh items a placement made, with their values. */
export type Fresh = (readonly [Id, Value])[];

/**
 * What a record's edits leave for the laws: the items it placed (fresh and moved), those a
 * retraction named that render elsewhere, the items it moved with where each stood, the placements
 * a move found live beside the one it left, and the items it moved that were retracted already.
 */
export class Settle {
  readonly placed: Id[] = [];
  readonly retracted: Id[] = [];
  readonly moved: (readonly [Id, Left])[] = [];
  readonly older: (readonly [Id, Id])[] = [];
  /** Moved items that were retracted before the move placed them again. */
  readonly prior: Id[] = [];
}

/** One placement as the laws read it: its list, its visible rank there, its key and its tag. */
interface Live {
  readonly parent: Id | undefined;
  readonly rank: number;
  readonly key: Id;
  readonly tag: Tag;
}

/** What a placement places: fresh items' values, or an existing item. */
type Arrival =
  | { readonly kind: "values"; readonly values: readonly Value[] }
  | { readonly kind: "item"; readonly item: Id };

/** A run of placement keys: its first, its length and the list holding it. */
interface Keyed {
  readonly first: Id;
  readonly len: number;
  readonly parent: Id | undefined;
}

/**
 * One sibling list: its placements' order tree with its writers' overrides and own-authored-delete
 * marks, and the view tree of the items they render.
 */
export class Sibling {
  overrides = new Held(OVERRIDE);
  marks = new Held(MARK);

  /** Whether its directory entry holds its pages (`Inline`). */
  inline = false;

  constructor(
    /** The node it lists the children of; none for a list's one and a tree's root list. */
    readonly parent: Id | undefined,
    public order: Order,
    public view: View,
    /** The list that may change it in place. */
    readonly owner: object,
  ) {}

  /** A copy `owner` may change, sharing the trees until either changes them. */
  copy(owner: object): Sibling {
    const out = new Sibling(this.parent, this.order.clone(), this.view.clone(), owner);
    out.overrides = this.overrides.clone();
    out.marks = this.marks.clone();
    out.inline = this.inline;
    return out;
  }

  /** The bytes its trees' level-0 pages encode to, counted until they pass `limit`. */
  content(limit: number): number {
    const total = this.order.content(limit);
    return total > limit ? total : total + this.view.content(limit - total);
  }

  /** Forget every row its trees were written in (`Trees.forget`). */
  forget(into: Nodes | undefined): void {
    this.order.forget(into);
    this.view.forget(into);
  }

  lane(): Lane {
    return new Lane(this);
  }
}

/** An item's leaf before its slot is known: rebuilt, as every stale leaf, when a root is read. */
const pending = (item: Id): Leaf => new Row(item.bytes, 1, new Uint8Array(0), undefined);

const same = (a: Id | undefined, b: Id | undefined): boolean =>
  a === undefined ? b === undefined : a.equals(b);

/** A sibling list's pages take their container when first written. */
/** The page container of a tree no row holds yet, which takes one from the field when it is written. */
export const UNWRITTEN = 0xffffffff;

/** The container a version's tops write their pages under, when they name a page. */
export const written = (roots: Roots): number | undefined =>
  roots.order?.key.position.container ?? roots.view?.container();

/** Lists in Rust's `Option<Id>` order: none first, then by id. */
const lists = (a: Id | undefined, b: Id | undefined): number => {
  if (a === undefined) return b === undefined ? 0 : -1;
  if (b === undefined) return 1;
  return Id.compare(a, b);
};

/**
 * A list or a tree. Every table it keeps is one a clone shares (`Slots`, `Ids`), so a version or a
 * `B` costs a count, not the list.
 */
export class List {
  /** Sibling lists; the root list is the first, and every other is found by its parent node. */
  #lists = new Slots<Sibling>();
  #siblings = new Ids();
  /** Each run of placement keys, found by its first. */
  #keys = new Slots<Keyed>();
  #keyed = new Ids();
  /** A plain list's values, each found by its item, kept for the item's life. */
  #values = new Slots<readonly [Id, Value]>();
  #valued = new Ids();
  /** Items whose leaf must be rebuilt before a root is read. */
  #stale = new Map<string, Id>();
  /** Sibling lists changed since they were last written, by their parent's key ("" for none). */
  #unsaved = new Map<string, Id | undefined>();
  /** What the sibling lists this list may change in place carry as their owner. */
  #owner: object = {};
  /** The field's reclaims, which every sibling list's order reads its authors through. */
  #aliases = Aliases.empty;

  constructor(
    readonly container: number,
    readonly tree: boolean,
    /** Items are plain values, each its own identity, rather than maps. */
    readonly plain: boolean,
  ) {
    this.#lists.push(
      new Sibling(undefined, new Order(container), new View(container), this.#owner),
    );
  }

  /** The same list, its tables shared until either changes them. */
  clone(): List {
    const out = new List(this.container, this.tree, this.plain);
    out.#lists = this.#lists.clone();
    out.#siblings = this.#siblings.clone();
    out.#keys = this.#keys.clone();
    out.#keyed = this.#keyed.clone();
    out.#values = this.#values.clone();
    out.#valued = this.#valued.clone();
    out.#stale = new Map(this.#stale);
    out.#unsaved = new Map(this.#unsaved);
    out.#aliases = this.#aliases;
    this.#owner = {};
    return out;
  }

  #unsave(parent: Id | undefined): void {
    this.#unsaved.set(parent?.key ?? "", parent);
  }

  /** The list holding placement `key`, when the list holds it. */
  #holding(key: Id): Keyed | undefined {
    const at = this.#keyed.floor(key);
    const held = at === undefined ? undefined : this.#keys.get(at);
    return held !== undefined && key.clock < held.first.clock + held.len ? held : undefined;
  }

  /** The list holding placement `key`. */
  holder(key: Id): Id | undefined {
    const held = this.#holding(key);
    if (held === undefined)
      throw new EmbeddedInvariantError("sequence: a placement the list does not hold");
    return held.parent;
  }

  #slot(parent: Id | undefined): number | undefined {
    if (parent === undefined) return 0;
    const at = this.#siblings.floor(parent);
    return at !== undefined && same(this.#lists.get(at).parent, parent) ? at : undefined;
  }

  /** Sibling list `slot`, this list's own to change. */
  #own(slot: number): Sibling {
    const held = this.#lists.get(slot);
    if (held.owner === this.#owner) return held;
    const own = held.copy(this.#owner);
    this.#lists.set(slot, own);
    return own;
  }

  /** Sibling list `parent`, made when first named, this list's own to change. */
  #sibling(parent: Id | undefined): Sibling {
    this.#unsave(parent);
    const slot = this.#slot(parent);
    if (slot !== undefined) return this.#own(slot);
    const container = parent === undefined ? this.container : UNWRITTEN;
    const made = new Sibling(parent, new Order(container), new View(container), this.#owner);
    made.order.aliases = this.#aliases;
    if (parent !== undefined) this.#siblings.set(parent, this.#lists.push(made));
    return made;
  }

  #held(parent: Id | undefined): Sibling {
    const slot = this.#slot(parent);
    if (slot === undefined)
      throw new EmbeddedInvariantError("sequence: a list the tree does not hold");
    return this.#lists.get(slot);
  }

  /** The sibling list under `parent` (the root list for none). */
  list(parent: Id | undefined): Sibling | undefined {
    const slot = this.#slot(parent);
    return slot === undefined ? undefined : this.#lists.get(slot);
  }

  /** A plain list item's value. */
  value(item: Id): Value | undefined {
    const at = this.#valued.floor(item);
    const held = at === undefined ? undefined : this.#values.get(at);
    return held !== undefined && held[0].equals(item) ? held[1] : undefined;
  }

  #keep(item: Id, value: Value): void {
    this.#valued.set(item, this.#values.push([item, value]));
  }

  #file(first: Id, len: number, parent: Id | undefined): void {
    this.#keyed.set(first, this.#keys.push({ first, len, parent }));
  }

  /** Placement `key`, where it stands, and its list, when the list holds it. */
  #find(key: Id): readonly [Id | undefined, Spot] | undefined {
    const held = this.#holding(key);
    if (held === undefined) return undefined;
    const slot = this.#slot(held.parent);
    const spot = slot === undefined ? undefined : this.#lists.get(slot).order.locate(key);
    return spot === undefined ? undefined : [held.parent, spot];
  }

  /** Placement `key`, where it stands, and its list. */
  #spot(key: Id): readonly [Id | undefined, Spot] {
    const found = this.#find(key);
    if (found === undefined)
      throw new EmbeddedInvariantError("sequence: a placement the list does not hold");
    return found;
  }

  /** The item a placement places. */
  static item(this: void, spot: Spot): Id {
    const item = spot.run.extra?.item;
    return item === undefined ? spot.id : item.add(spot.offset);
  }

  /** `item`'s newest placement, where it stands, and its list, when the list holds it. */
  #last(item: Id): readonly [Id | undefined, Spot] | undefined {
    const first = this.#find(item);
    if (first === undefined) return undefined;
    const latest = first[1].run.extra?.latest;
    return latest === undefined ? first : this.#find(latest);
  }

  /** `item`'s newest placement, where it stands, and its list. */
  #tail(item: Id): readonly [Id | undefined, Spot] {
    const found = this.#last(item);
    if (found === undefined)
      throw new EmbeddedInvariantError("sequence: a placement the list does not hold");
    return found;
  }

  /** Whether the list holds `item`'s first placement. */
  holds(item: Id): boolean {
    return this.#last(item) !== undefined;
  }

  /**
   * Whether a node above `item` has been collected: a node retracted past every record's reach
   * takes every node under it out of reach with it (docs/laws/conflicts.md, Placements).
   */
  orphan(item: Id): boolean {
    const seen = new Set<string>();
    let at = item;
    for (;;) {
      if (seen.has(at.key)) return false;
      seen.add(at.key);
      const node = this.#last(at)?.[0];
      if (node === undefined) return false;
      if (!this.holds(node)) return true;
      at = node;
    }
  }

  /** The node `item` renders under: its newest placement's list's, while that placement renders. */
  #parent(item: Id): Id | undefined {
    if (!this.holds(item)) return undefined;
    const [parent, spot] = this.#tail(item);
    return spot.run.visible ? parent : undefined;
  }

  /** Whether `node` stands under `ancestor`, or on a cycle, through the placements that render. */
  #under(node: Id, ancestor: Id): boolean {
    const seen = new Set<string>();
    let at: Id | undefined = node;
    while (at !== undefined) {
      if (at.equals(ancestor) || seen.has(at.key)) return true;
      seen.add(at.key);
      at = this.#parent(at);
    }
    return false;
  }

  /**
   * Whether `item` is retracted, and by which flag: its newest placement's own, or a node's above
   * it whose flag is newer than every placement on the way up to it.
   */
  retracted(item: Id): Tag | undefined {
    const [above, spot] = this.#tail(item);
    const flag = spot.run.retracted;
    if (flag !== undefined) return flag;
    if (!this.tree || !spot.run.visible) return undefined;
    let parent = above;
    let link = spot.tag;
    const seen = new Set<string>([item.key]);
    while (parent !== undefined) {
      const node: Id = parent;
      if (seen.has(node.key)) break;
      seen.add(node.key);
      // A node collection took out was retracted past every record's reach, and every node under it
      // with it.
      if (!this.holds(node)) return new Tag(0, 0);
      const [higher, held] = this.#tail(node);
      const over = held.run.retracted;
      if (over !== undefined) return Tag.compare(link, over) < 0 ? over : undefined;
      if (!held.run.visible) break;
      if (Tag.compare(held.tag, link) > 0) link = held.tag;
      parent = higher;
    }
    return undefined;
  }

  /** An item's map changed: its leaf names the map's root. */
  touch(item: Id): void {
    this.#stale.set(item.key, item);
  }

  /** Whether `item`'s newest placement carries a retraction's flag of its own. */
  flagged(item: Id): boolean {
    return this.#tail(item)[1].run.retracted !== undefined;
  }

  /** A list's view changed: its parent node's leaf holds the list's tree. */
  #touched(parent: Id | undefined): void {
    if (this.tree && parent !== undefined) this.#stale.set(parent.key, parent);
  }

  #show(parent: Id | undefined, rank: number, items: readonly Id[]): void {
    this.#sibling(parent).view.replace(rank, rank, items.map(pending));
    for (const item of items) this.#stale.set(item.key, item);
    this.#touched(parent);
  }

  #hide(parent: Id | undefined, from: number, to: number): void {
    this.#sibling(parent).view.replace(from, to, []);
    this.#touched(parent);
  }

  /**
   * Chain placement `key` onto `item`'s placements: its newest so far names it next, and its first
   * names it newest.
   */
  #link(item: Id, key: Id): void {
    const [tailParent, prev] = this.#tail(item);
    this.#sibling(tailParent).order.update(prev.total, prev.total + 1, (run) => {
      run.held().next = key;
    });
    const [firstParent, first] = this.#spot(item);
    this.#sibling(firstParent).order.update(first.total, first.total + 1, (run) => {
      run.held().latest = key;
    });
  }

  #origin(parent: Id | undefined, id: Id | undefined): Spot | undefined {
    if (id === undefined) return undefined;
    const spot = this.#held(parent).order.locate(id);
    if (spot === undefined)
      throw new EmbeddedInvariantError("sequence: an origin the list does not hold");
    return spot;
  }

  /**
   * Place a run on `placing.writer`'s branch of list `parent` whose origins are `left` and `right`:
   * fresh items `first..` with their values, or one placement of an existing item keyed `first`.
   */
  #arrive(
    parent: Id | undefined,
    left: Id | undefined,
    right: Id | undefined,
    first: Id,
    content: Arrival,
    placing: Placing,
    op: { next: number },
  ): Placed {
    this.#sibling(parent);
    const low = this.#origin(parent, left);
    const high = this.#origin(parent, right);
    const lane = this.#sibling(parent).lane();
    const frame = lane.frame(placing);
    const placement = lane.integrate(frame, low, high, placing);
    const tag = new Tag(placing.seq, op.next);
    op.next += 1;
    const canon = placement.cursor?.id;
    const len = content.kind === "values" ? content.values.length : 1;
    const run = new Run(first, len, canon, placement.depth, tag);
    if (content.kind === "item") run.held().item = content.item;
    lane.insert(placement, run, [left, right], placing);
    this.#file(first, len, parent);
    let items: Id[];
    let placed: (readonly [Id, Content])[];
    if (content.kind === "values") {
      items = [];
      placed = [];
      content.values.forEach((value, offset) => {
        const item = first.add(offset);
        items.push(item);
        if (this.plain) this.#keep(item, value);
        placed.push([item, { kind: "value", value }]);
      });
    } else {
      this.#link(content.item, first);
      items = [content.item];
      placed = [[first, { kind: "item", item: content.item }]];
    }
    this.#show(parent, placement.rank, items);
    return {
      op: { kind: "list", op: { kind: "place", parent, left: canon, items: placed } },
      rank: placement.rank,
      len,
      scanned: placement.scanned,
    };
  }

  /**
   * Take placement `key` out under `tag` when it renders: a move's source, a superseded placement or
   * a retracted item's.
   */
  #unplace(key: Id, retract: boolean, fixup: boolean, tag: Tag): Placed | undefined {
    const [parent, spot] = this.#spot(key);
    if (!spot.run.visible) return undefined;
    this.#sibling(parent).lane().take(spot, spot, tag, retract);
    this.#hide(parent, spot.visible, spot.visible + 1);
    return {
      op: { kind: "list", op: { kind: "unplace", target: key, retract, fixup } },
      rank: spot.visible,
      len: 1,
      scanned: 0,
    };
  }

  /**
   * Where `item` stands before a move takes it (the cycle law puts it back there), and a live
   * placement of it other than `leaves`, which the move leaves to the laws.
   */
  #standing(item: Id, leaves: Id): readonly [Left, Id | undefined] {
    const [from, spot] = this.#spot(leaves);
    let parent = from;
    let live: Spot | undefined;
    let other: Id | undefined;
    if (spot.run.visible) live = spot;
    else {
      const [held, tail] = this.#tail(item);
      parent = held;
      if (tail.run.visible) {
        live = tail;
        other = tail.id;
      }
    }
    if (live === undefined) return [undefined, other];
    const before =
      live.visible === 0 ? undefined : this.#held(parent).order.seekVisible(live.visible - 1);
    return [[parent, before === undefined ? undefined : List.item(before)], other];
  }

  /** The step of a move that takes `item` from `leaves`: its op, when `leaves` still renders. */
  #leave(
    item: Id,
    leaves: Id,
    placing: Placing,
    op: { next: number },
    settle: Settle,
  ): Placed | undefined {
    const [, spot] = this.#spot(leaves);
    if (!List.item(spot).equals(item))
      throw new EmbeddedInvariantError("sequence: a move from a placement of another item");
    if (this.retracted(item) !== undefined) settle.prior.push(item);
    const [left, other] = this.#standing(item, leaves);
    settle.moved.push([item, left]);
    if (other !== undefined) settle.older.push([item, other]);
    if (!spot.run.visible) return undefined;
    const tag = new Tag(placing.seq, op.next);
    op.next += 1;
    return this.#unplace(leaves, false, false, tag);
  }

  /**
   * A retraction's range, expanded at this list into its intervals, each taken out with its
   * subtree's flag; an item the range named that a concurrent move placed elsewhere is left to the
   * laws.
   */
  #retract(range: Range, placing: Placing, op: { next: number }, settle: Settle): Placed[] {
    const parent = this.holder(range.first);
    const sibling = this.#sibling(parent);
    const ends = Lane.ends(sibling.order, range.first, range.last);
    const [intervals, passed] = sibling.lane().select(range, ends, placing);
    const moved: (readonly [Id, Id])[] = [];
    for (const [from, to] of passed)
      for (let at = from; at < to; at++) {
        const spot = this.#held(parent).order.seek(at);
        if (spot === undefined)
          throw new EmbeddedInvariantError("sequence: a passed placement past the order");
        moved.push([spot.id, List.item(spot)]);
      }
    const out: Placed[] = [];
    for (const interval of intervals) {
      const tag = new Tag(placing.seq, op.next);
      op.next += 1;
      const held = this.#sibling(parent);
      const [low, high] = Lane.ends(held.order, interval.first, interval.last);
      const [from, to] = Lane.ranks(low, high);
      held.lane().take(low, high, tag, true);
      this.#hide(parent, from, to);
      out.push({
        op: { kind: "list", op: { kind: "retract", interval } },
        rank: from,
        len: to - from,
        scanned: 0,
      });
    }
    for (const [key, item] of moved)
      if (this.#elsewhere(key, placing.writer)) settle.retracted.push(item);
    return out;
  }

  /**
   * Whether the item placed at `key`, which the record's `B` rendered there and another entry took
   * out since, renders now at a placement no record of `writer` made: its placements after `key` are
   * the moves that took it, none of them the writer's own.
   */
  #elsewhere(key: Id, writer: Writer): boolean {
    let [, last] = this.#spot(key);
    let next = last.run.extra?.next;
    while (next !== undefined) {
      const [, spot] = this.#spot(next);
      if (this.#aliases.of(spot.run.author).equals(writer)) return false;
      next = spot.run.extra?.next;
      last = spot;
    }
    return last.run.visible;
  }

  /**
   * Every placement of `item` that renders, ordered by list and rank: its newest, and the live ones
   * a move found beside the one it left.
   */
  #live(item: Id, older: readonly (readonly [Id, Id])[]): Live[] {
    const keys = [this.#tail(item)[1].id];
    for (const [held, key] of older)
      if (held.equals(item) && !keys.some((known) => known.equals(key))) keys.push(key);
    const out: Live[] = [];
    for (const key of keys) {
      const [parent, spot] = this.#spot(key);
      if (spot.run.visible) out.push({ parent, rank: spot.visible, key, tag: spot.tag });
    }
    return out.sort((a, b) => lists(a.parent, b.parent) || a.rank - b.rank);
  }

  /**
   * The laws a record's placements leave (docs/laws/conflicts.md, Placements): its placements of
   * retracted items and the other placements of the items it retracted taken out with their
   * subtrees, its moved items' superseded placements taken out, and at the head a tree move that
   * closes a cycle put back where it stood.
   */
  settle(settle: Settle, placing: Placing, op: { next: number }): Placed[] {
    const wanted: (readonly [Id, boolean, boolean])[] = [];
    for (const item of settle.placed)
      if (settle.prior.some((held) => held.equals(item)) || this.retracted(item) !== undefined)
        wanted.push([item, true, false]);
    for (const item of settle.retracted) wanted.push([item, true, false]);
    for (const [item] of settle.moved) wanted.push([item, false, true]);
    const out: Placed[] = [];
    for (const [item, retract, keep] of wanted)
      for (;;) {
        let live = this.#live(item, settle.older);
        if (keep) {
          let newest: Tag | undefined;
          for (const held of live) newest = Tag.newest(newest, held.tag);
          if (newest !== undefined) {
            const kept = newest;
            live = live.filter((held) => !held.tag.equals(kept));
          }
        }
        const first = live[0];
        if (first === undefined) break;
        const tag = new Tag(placing.seq, op.next);
        op.next += 1;
        const placed = this.#unplace(first.key, retract, true, tag);
        if (placed !== undefined) out.push(placed);
      }
    if (this.tree && placing.seq < FOLD)
      for (const [item, left] of settle.moved) out.push(...this.#cycle(item, left, placing, op));
    return out;
  }

  /**
   * The cycle law (head only): a moved node whose new parent stands under it is taken out and put
   * back after the node it stood after, under its old parent (the root when that parent now stands
   * under it).
   */
  #cycle(item: Id, left: Left, placing: Placing, op: { next: number }): Placed[] {
    const live = this.#live(item, []);
    const held = live[0];
    if (held === undefined || live.length !== 1) return [];
    const parent = held.parent;
    if (parent === undefined) return [];
    if (!parent.equals(item) && !this.#under(parent, item)) return [];
    const key = held.key;
    const out: Placed[] = [];
    const tag = new Tag(placing.seq, op.next);
    op.next += 1;
    const taken = this.#unplace(key, false, true, tag);
    if (taken !== undefined) out.push(taken);
    let back = left?.[0];
    const before = left?.[1];
    if (back !== undefined && (back.equals(item) || this.#under(back, item))) back = undefined;
    let cursor: Spot | undefined;
    if (before !== undefined) {
      const [beforeParent, spot] = this.#tail(before);
      if (same(beforeParent, back) && spot.run.visible) cursor = spot;
    }
    const putBack = new Tag(placing.seq, op.next);
    op.next += 1;
    const revert = new Id(Writer.revert(key), 0);
    const rank = cursor === undefined ? 0 : cursor.visible + 1;
    const canon = cursor?.id;
    const depth = cursor === undefined ? 0 : cursor.depth + 1;
    const run = new Run(revert, 1, canon, depth, putBack);
    run.held().item = item;
    this.#sibling(back).order.insertAfter(cursor, run);
    this.#file(revert, 1, back);
    this.#link(item, revert);
    this.#show(back, rank, [item]);
    out.push({
      op: {
        kind: "list",
        op: { kind: "place", parent: back, left: canon, items: [[revert, { kind: "item", item }]] },
      },
      rank,
      len: 1,
      scanned: 0,
    });
    return out;
  }

  /**
   * Place a record's edit on `placing.writer`'s branch at the head (or on a `B` it folds into), its
   * ids minted from `mint`: the canonical ops it becomes, numbered on from `op.next`, and the fresh
   * items it placed with their values.
   */
  place(
    edit: ListEdit,
    placing: Placing,
    mint: Mint,
    op: { next: number },
    settle: Settle,
  ): readonly [Placed[], Fresh] {
    if (edit.kind === "place") {
      const first = mint.take(edit.values.length);
      const placed = this.#arrive(
        edit.parent,
        edit.left,
        edit.right,
        first,
        { kind: "values", values: edit.values },
        placing,
        op,
      );
      const fresh: Fresh = edit.values.map((value, offset) => [first.add(offset), value]);
      for (const [item] of fresh) settle.placed.push(item);
      return [[placed], fresh];
    }
    if (edit.kind === "retract") return [this.#retract(edit.range, placing, op, settle), []];
    const key = mint.take(1);
    const out: Placed[] = [];
    const left = this.#leave(edit.item, edit.leaves, placing, op, settle);
    if (left !== undefined) out.push(left);
    out.push(
      this.#arrive(
        edit.parent,
        edit.left,
        edit.right,
        key,
        { kind: "item", item: edit.item },
        placing,
        op,
      ),
    );
    settle.placed.push(edit.item);
    return [out, []];
  }

  /**
   * Resolve one positional change on this `B` (its writer's branch at `base`, its in-flight records
   * folded), applying it as it goes: its edit, and the fresh items it placed.
   */
  resolve(
    index: number,
    change: Change,
    placing: Placing,
    mint: Mint,
    op: { next: number },
    settle: Settle,
  ): readonly [ListEdit, Fresh] | undefined {
    let edit: ListEdit;
    if (change.kind === "place") {
      if (change.values.length === 0) return undefined;
      const [left, right] = this.#gap(change.parent, change.rank, placing);
      edit = { kind: "place", parent: change.parent, left, right, values: change.values };
    } else if (change.kind === "retract") {
      const spot = this.#at(change.parent, change.rank);
      if (!List.item(spot).equals(change.id))
        throw new EmbeddedInvalidArgumentError("a retraction of an item not at its rank");
      edit = { kind: "retract", range: { first: spot.id, last: spot.id, frame: index } };
    } else if (change.kind === "move") {
      const spot = this.#at(change.from, change.at);
      if (!List.item(spot).equals(change.id))
        throw new EmbeddedInvalidArgumentError("a move of an item not at its rank");
      const leaves = spot.id;
      const key = mint.take(1);
      this.#leave(change.id, leaves, placing, op, settle);
      const [left, right] = this.#gap(change.to, change.rank, placing);
      this.#arrive(change.to, left, right, key, { kind: "item", item: change.id }, placing, op);
      settle.placed.push(change.id);
      return [{ kind: "move", item: change.id, leaves, parent: change.to, left, right }, []];
    } else throw new EmbeddedInvalidArgumentError("a change a list does not take");
    const [, fresh] = this.place(edit, placing, mint, op, settle);
    return [edit, fresh];
  }

  /** The item at visible rank `rank` of list `parent`. */
  #at(parent: Id | undefined, rank: number): Spot {
    const spot = this.#held(parent).order.seekVisible(rank);
    if (spot === undefined) throw new EmbeddedInvalidArgumentError("a rank past the list's end");
    return spot;
  }

  /** The origins of a placement at visible rank `rank` of list `parent` on the writer's branch. */
  #gap(
    parent: Id | undefined,
    rank: number,
    placing: Placing,
  ): readonly [Id | undefined, Id | undefined] {
    const sibling = this.#sibling(parent);
    const frame = sibling.lane().frame(placing);
    const [left, right] = new Resolve(sibling.order, placing.writer, placing.base).gap(frame, rank);
    return [left?.id, right?.id];
  }

  /**
   * Apply another writer's canonical op. `owner` is the writer a Head entry was written for, whose
   * own its placements are. Answers the fresh items it placed with their values.
   */
  apply(op: ListOp, tag: Tag, owner: Writer | undefined): Fresh {
    if (op.kind === "place") return this.#put(op.parent, op.left, op.items, tag, owner);
    if (op.kind === "retract") {
      const parent = this.holder(op.interval.first);
      const sibling = this.#sibling(parent);
      const [low, high] = Lane.ends(sibling.order, op.interval.first, op.interval.last);
      const [from, to] = Lane.ranks(low, high);
      sibling.lane().take(low, high, tag, true);
      this.#hide(parent, from, to);
      return [];
    }
    if (this.#unplace(op.target, op.retract, false, tag) === undefined)
      throw new EmbeddedInvariantError("sequence: an unplace of a placement that does not render");
    return [];
  }

  /** A canonical placement: right after `left`, as its newest child. */
  #put(
    parent: Id | undefined,
    left: Id | undefined,
    items: readonly (readonly [Id, Content])[],
    tag: Tag,
    owner: Writer | undefined,
  ): Fresh {
    let cursor: Spot | undefined;
    if (left !== undefined) {
      cursor = this.#sibling(parent).order.locate(left);
      if (cursor === undefined)
        throw new EmbeddedInvariantError(
          "sequence: a placement after a key the list does not hold",
        );
      if (!cursor.run.visible)
        throw new EmbeddedInvariantError("sequence: a placement after a key that does not render");
    }
    const fresh: Fresh = [];
    let at = 0;
    while (at < items.length) {
      const [key, content] = items[at] as readonly [Id, Content];
      let len = 1;
      if (content.kind === "value")
        for (;;) {
          const next = items[at + len];
          if (next === undefined || next[1].kind !== "value") break;
          if (!key.add(len - 1).precedes(next[0])) break;
          len += 1;
        }
      const rank = cursor === undefined ? 0 : cursor.visible + 1;
      const depth = cursor === undefined ? 0 : cursor.depth + 1;
      const run = new Run(key, len, cursor?.id, depth, tag);
      if (owner !== undefined && !owner.equals(key.writer)) run.held().owner = owner;
      if (content.kind === "item") run.held().item = content.item;
      const named = cursor?.total;
      const order = this.#sibling(parent).order;
      order.insertAfter(cursor, run);
      // The left is the run's parent, which any branch reads as its left origin, so its `named`
      // rises to the placement, as the sequencer's raise did (docs/laws/retention.md).
      if (named !== undefined) order.tag(named, named + 1, new Lazy(undefined, undefined, tag.seq));
      this.#file(key, len, parent);
      let placed: Id[];
      if (content.kind === "item") {
        this.#link(content.item, key);
        placed = [content.item];
      } else {
        placed = [];
        for (let offset = 0; offset < len; offset++) {
          const item = key.add(offset);
          placed.push(item);
          const held = (items[at + offset] as readonly [Id, Content])[1];
          if (held.kind === "value") {
            if (this.plain) this.#keep(item, held.value);
            fresh.push([item, held.value]);
          }
        }
      }
      this.#show(parent, rank, placed);
      cursor = this.#sibling(parent).order.locate(key.add(len - 1));
      at += len;
    }
    return fresh;
  }

  /**
   * Every item whose leaf a root rebuilds: the stale ones, and in a tree every node above one, whose
   * leaf holds its children's tree.
   */
  stale(): Id[] {
    const out = [...this.#stale.values()].sort(Id.compare);
    if (this.tree) {
      const seen = new Set(out.map((item) => item.key));
      for (let at = 0; at < out.length; at++) {
        const parent = this.#parent(out[at] as Id);
        if (parent !== undefined && !seen.has(parent.key)) {
          seen.add(parent.key);
          out.push(parent);
        }
      }
    }
    return out;
  }

  /** The node depth of `item` in a tree: its ancestors through placements that render. */
  #depth(item: Id): number {
    const seen = new Set<string>();
    let at = item;
    let depth = 0;
    for (;;) {
      const parent = this.#parent(at);
      if (parent === undefined || seen.has(parent.key)) return depth;
      seen.add(parent.key);
      depth += 1;
      at = parent;
    }
  }

  /**
   * Rebuild every stale leaf from its slot (`slots`: each item's slot bytes by its key, `0x00 ‖
   * val(v)` or `0x01 ‖ kind ‖ root`), a tree's deepest first, each node's leaf over its children's
   * tree; then the list's root, `H(root, tag ‖ tree(L))`.
   */
  root(slots: ReadonlyMap<string, Uint8Array>, hashes: Hashes): Uint8Array {
    const tag = this.tree ? 0x04 : 0x03;
    const heap = new Heap<readonly [number, Id]>((a, b) => a[0] - b[0] || Id.compare(a[1], b[1]));
    for (const item of this.#stale.values()) heap.push([this.tree ? this.#depth(item) : 0, item]);
    this.#stale = new Map();
    const done = new Set<string>();
    for (;;) {
      const top = heap.pop();
      if (top === undefined) break;
      const [depth, item] = top;
      if (done.has(item.key)) continue;
      done.add(item.key);
      if (!this.holds(item)) continue;
      const [parent, spot] = this.#tail(item);
      if (!spot.run.visible) continue;
      const bytes = new Grammar().byte(tag).id(item);
      const slot = slots.get(item.key);
      if (slot !== undefined) bytes.raw(slot);
      else bytes.byte(0).value(this.value(item) ?? null);
      if (this.tree) {
        const children = this.list(item);
        bytes.raw(children === undefined ? Digest.tree(undefined) : children.view.digest(hashes));
      }
      const value = this.plain ? this.value(item) : undefined;
      this.#sibling(parent).view.replace(spot.visible, spot.visible + 1, [
        new Row(item.bytes, 1, bytes.bytes, value === undefined ? undefined : Values.encode(value)),
      ]);
      if (this.tree && parent !== undefined && !done.has(parent.key))
        heap.push([Math.max(depth - 1, 0), parent]);
    }
    const tree = this.#lists.get(0).view.digest(hashes);
    return Digest.root(new Grammar().byte(tag).raw(tree));
  }

  /** A reclaim of every sibling list: `Lane.reclaim`, and the lists made later read it too. */
  reclaim(from: Writer, to: Writer): void {
    for (let slot = 0; slot < this.#lists.length; slot++) {
      const own = this.#own(slot);
      own.lane().reclaim(from, to);
      this.#unsave(own.parent);
    }
    this.#aliases = this.#aliases.add(from, to);
  }

  /** Every sibling list. */
  siblings(): Sibling[] {
    const out: Sibling[] = [];
    for (let slot = 0; slot < this.#lists.length; slot++) out.push(this.#lists.get(slot));
    return out;
  }

  /**
   * Drop placements `first..first + len` at head seq `seq`, each stretch of them one sibling list
   * holds together on its own (docs/laws/retention.md).
   */
  dropIds(first: Id, len: number, seq: number): void {
    const order = this.#sibling(this.holder(first)).order;
    let at = 0;
    while (at < len) {
      const id = first.add(at);
      const spot = order.locate(id);
      if (spot === undefined)
        throw new EmbeddedInvariantError("sequence: a drop of a placement the list does not hold");
      const count = Math.min(spot.run.len - spot.offset, len - at);
      Collect.drop(order, id, count, seq);
      at += count;
    }
  }

  /**
   * Purge dropped placements `first..first + len`, one run of one sibling list. An item's first
   * placement that names its newest is kept while that placement stands undropped: it is how the
   * item is found.
   */
  purge(first: Id, len: number): boolean {
    const [parent, spot] = this.#spot(first);
    const latest = spot.run.extra?.latest;
    if (latest !== undefined) {
      const tail = this.#find(latest);
      if (tail !== undefined && tail[1].run.dropped === undefined) return false;
    }
    Collect.purge(this.#sibling(parent).order, first, len);
    return true;
  }

  /** Whether any sibling list holds `writer`'s overrides or own-authored-delete marks. */
  keeps(writer: Writer): boolean {
    return this.siblings().some(
      (sibling) => sibling.overrides.of(writer).length > 0 || sibling.marks.of(writer).length > 0,
    );
  }

  /**
   * Clear `writer`'s overrides and own-authored-delete marks its pin `pin` has reached, in every
   * sibling list holding any.
   */
  expire(writer: Writer, pin: number): number {
    let gone = 0;
    for (let slot = 0; slot < this.#lists.length; slot++) {
      const held = this.#lists.get(slot);
      const reached =
        (held.overrides.of(writer)[0]?.placed.seq ?? Number.POSITIVE_INFINITY) <= pin ||
        (held.marks.of(writer)[0]?.seq ?? Number.POSITIVE_INFINITY) <= pin;
      if (reached) {
        gone += this.#own(slot).lane().expire(writer, pin);
        this.#unsave(held.parent);
      }
    }
    return gone;
  }

  /**
   * Purge, in every sibling list, each dropped run no record standing at or past `pin` can read
   * (docs/laws/retention.md), but an item's first placement that names its newest while that
   * stands.
   */
  collect(pin: number): boolean {
    let purged = false;
    for (let slot = 0; slot < this.#lists.length; slot++) {
      const held = this.#lists.get(slot);
      let at = 0;
      for (;;) {
        const found = this.#lists.get(slot).order.purgeable(at, pin, held.overrides);
        if (found === undefined) break;
        const [next, ready] = found;
        at = next;
        if (ready === undefined) continue;
        const [first, len] = ready;
        if (this.purge(first, len)) {
          this.#unsave(held.parent);
          purged = true;
        } else at = next + len;
      }
    }
    return purged;
  }

  /**
   * Write every sibling list's pages changed since, into its directory entry or as rows at the
   * store's version (`Inline.persist`): each list's tops and the pages its entry holds, by its
   * parent. A list first written takes its pages' container from `next`, so no two containers of
   * a field write at one position.
   */
  persist(
    nodes: Nodes,
    hashes: Hashes,
    next: { next: number },
  ): (readonly [Id | undefined, Roots, Inline | undefined])[] {
    const unsaved = [...this.#unsaved.values()].sort(lists);
    this.#unsaved = new Map();
    const out: (readonly [Id | undefined, Roots, Inline | undefined])[] = [];
    for (const parent of unsaved) {
      const slot = this.#slot(parent);
      if (slot === undefined) continue;
      const sibling = this.#own(slot);
      if (sibling.order.container === UNWRITTEN) {
        sibling.order.container = next.next;
        sibling.view.container = next.next;
        next.next += 1;
      }
      const [roots, inline] = Inline.persist(nodes, sibling.inline, sibling, (into) => ({
        order: sibling.order.persist(into),
        view: sibling.view.persist(into, hashes),
        marks: undefined,
        aliases: this.#aliases,
      }));
      sibling.inline = inline !== undefined;
      out.push([parent, roots, inline]);
    }
    return out;
  }

  /**
   * A sibling list a persisted version holds, under `parent`: its runs filed by key, its writers'
   * overrides and marks read off them, and a plain list's values off its leaves; its pages are
   * `inline`'s while its directory entry holds them.
   */
  restore(
    parent: Id | undefined,
    nodes: Nodes,
    roots: Roots,
    inline: Inline | undefined,
    next: { next: number },
  ): void {
    let container = written(roots);
    if (container === undefined) {
      container = next.next;
      next.next += 1;
    }
    const order = Order.open(container, roots.order);
    order.aliases = roots.aliases;
    this.#aliases = roots.aliases;
    const view = View.open(container, roots.view);
    const tops = [
      roots.order?.key,
      roots.view?.node.kind === "page" ? roots.view.node.key : undefined,
    ];
    Pages.walk(
      inline ?? nodes,
      tops.filter((key) => key !== undefined),
      (page, key) => {
        if (page.tree === "order") order.load(page, key);
        else view.load(page, key);
      },
    );
    const [overrides, marks] = Lane.indexed(order);
    for (const run of order.runs()) this.#file(run.first, run.len, parent);
    if (this.plain)
      for (const leaf of view.all()) {
        const item = Id.decode(leaf.key);
        if (item === undefined)
          throw new EmbeddedInvariantError("sequence: a list leaf keyed by no id");
        if (leaf.data === undefined)
          throw new EmbeddedInvariantError("sequence: a plain list leaf with no value");
        this.#keep(item, Values.decode(leaf.data));
      }
    const sibling = new Sibling(parent, order, view, this.#owner);
    sibling.overrides = overrides;
    sibling.marks = marks;
    sibling.inline = inline !== undefined;
    this.#unsaved.delete(parent?.key ?? "");
    const slot = this.#slot(parent);
    if (slot !== undefined) this.#lists.set(slot, sibling);
    else {
      const at = this.#lists.push(sibling);
      if (parent !== undefined) this.#siblings.set(parent, at);
    }
  }

  /** Visit the items list `parent` renders, in order, building nothing. */
  each(parent: Id | undefined, visit: (item: Id) => void): void {
    this.list(parent)?.view.each((leaf) => {
      const id = Id.decode(leaf.key);
      if (id !== undefined) visit(id);
    });
  }

  /** The items list `parent` renders, in order. */
  items(parent: Id | undefined): Id[] {
    const held = this.list(parent);
    if (held === undefined) return [];
    const out: Id[] = [];
    for (const leaf of held.view.all()) {
      const id = Id.decode(leaf.key);
      if (id !== undefined) out.push(id);
    }
    return out;
  }

  static writeEdit(this: void, edit: ListEdit, out: Bytes): void {
    switch (edit.kind) {
      case "place":
        out.byte(PLACE);
        Codec.optId(out, edit.parent);
        Codec.optId(out, edit.left);
        Codec.optId(out, edit.right);
        out.count(edit.values.length);
        for (const value of edit.values) out.value(value);
        return;
      case "retract":
        out.byte(RETRACT);
        Codec.range(out, edit.range);
        return;
      case "move":
        out.byte(MOVE);
        Codec.id(out, edit.item);
        Codec.id(out, edit.leaves);
        Codec.optId(out, edit.parent);
        Codec.optId(out, edit.left);
        Codec.optId(out, edit.right);
    }
  }

  static readEdit(this: void, tag: number, reader: Reader): ListEdit {
    switch (tag) {
      case PLACE: {
        const parent = Codec.readOptId(reader);
        const left = Codec.readOptId(reader);
        const right = Codec.readOptId(reader);
        const count = reader.count();
        const values: Value[] = [];
        for (let at = 0; at < count; at++) values.push(reader.value());
        return { kind: "place", parent, left, right, values };
      }
      case RETRACT:
        return { kind: "retract", range: Codec.readRange(reader) };
      default: {
        const item = Codec.readId(reader);
        const leaves = Codec.readId(reader);
        const parent = Codec.readOptId(reader);
        const left = Codec.readOptId(reader);
        return { kind: "move", item, leaves, parent, left, right: Codec.readOptId(reader) };
      }
    }
  }

  /** The ids it mints: a placed item each, and a move's new placement. */
  static minted(this: void, edit: ListEdit): number {
    switch (edit.kind) {
      case "place":
        return edit.values.length;
      case "move":
        return 1;
      case "retract":
        return 0;
    }
  }

  static writeOp(this: void, op: ListOp, out: Bytes): void {
    switch (op.kind) {
      case "place":
        out.byte(PLACE);
        Codec.optId(out, op.parent);
        Codec.optId(out, op.left);
        out.count(op.items.length);
        for (const [key, content] of op.items) {
          Codec.id(out, key);
          if (content.kind === "value") {
            out.byte(0);
            out.value(content.value);
          } else {
            out.byte(1);
            Codec.id(out, content.item);
          }
        }
        return;
      case "retract":
        out.byte(RETRACT);
        Codec.interval(out, op.interval);
        return;
      case "unplace":
        out.byte(UNPLACE);
        Codec.id(out, op.target);
        out.byte((op.retract ? 1 : 0) | (op.fixup ? 2 : 0));
    }
  }

  static readOp(this: void, tag: number, reader: Reader): ListOp {
    switch (tag) {
      case PLACE: {
        const parent = Codec.readOptId(reader);
        const left = Codec.readOptId(reader);
        const count = reader.count();
        const items: (readonly [Id, Content])[] = [];
        for (let at = 0; at < count; at++) {
          const key = Codec.readId(reader);
          const content: Content =
            reader.tag(2) === 0
              ? { kind: "value", value: reader.value() }
              : { kind: "item", item: Codec.readId(reader) };
          items.push([key, content]);
        }
        return { kind: "place", parent, left, items };
      }
      case RETRACT:
        return { kind: "retract", interval: Codec.readInterval(reader) };
      default: {
        const target = Codec.readId(reader);
        const flags = reader.byte();
        if (flags > 3) reader.refuse("unplace flags");
        return { kind: "unplace", target, retract: (flags & 1) === 1, fixup: (flags & 2) === 2 };
      }
    }
  }
}
