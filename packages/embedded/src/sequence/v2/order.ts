/**
 * A sequence container's order tree (architecture v2 §3.1): every placement, live and tombstoned,
 * in the shared order, held as a counted B-tree of runs in pre-order of the origin tree. Sibling
 * order is the sequence itself: a canonical insert goes right after its visible left, which is
 * where a newest child sits, and a purge removes a run in place, so its children keep the slot
 * inherited keys kept for them.
 *
 * The tree is the walker's run tree (`../tree`) over v2's runs: the run-start index to the leaf,
 * the parent-pointer walk for an id's place, run joining, and the lazy delete, retract and `named`
 * tags a range write leaves on the nodes covering it. It lives in memory; `persist` writes the
 * nodes changed since as pages, the page codec being only the persistence boundary. A version
 * opened from its top loads each page when a read first steps into it (`Need`, `load`), and an id
 * no loaded leaf holds is placed by the `Locator`. `crates/sequence/src/v2/order.rs` is the same.
 */
import { EmbeddedInvariantError, EmbeddedUnloadedError } from "../../lib/error";
import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import { Id } from "../id";
import { Starts } from "../starts";
import { type At, type Index, type Kind, type Slot, Tree } from "../tree";
import { Codec } from "./codec";
import { Run } from "./run";
import { Key, type Locator, Need, type Nodes, Position } from "./store";
import { DEEPEST, Lazy, Summary } from "./summary";
import type { Tag } from "./tag";

/** Children a page names at most, as the tree's leaves and nodes hold them. */
export const CAP = 32;

export type Body =
  | { readonly kind: "leaf"; readonly runs: Run[] }
  | { readonly kind: "branch"; readonly children: Child[] };

export class OrderPage {
  readonly tree = "order";

  constructor(
    readonly position: Position,
    /** The parent node's position. */
    readonly parent: Position | undefined,
    readonly body: Body,
  ) {}

  /** `position opt(parent) (0x00 count run* | 0x01 count (key summary lazy)*)`. */
  encode(): Uint8Array {
    return Bytes.encode((out) => {
      this.position.write(out);
      Codec.option(out, this.parent, (parent) => parent.write(out));
      const body = this.body;
      if (body.kind === "leaf") {
        out.byte(0);
        out.count(body.runs.length);
        for (const run of body.runs) run.write(out);
      } else {
        out.byte(1);
        out.count(body.children.length);
        for (const child of body.children) {
          child.key.write(out);
          child.summary.write(out);
          child.lazy.write(out);
        }
      }
    });
  }

  static decode(bytes: Uint8Array): OrderPage {
    const reader = new Reader(bytes);
    const position = Position.read(reader);
    const parent = Codec.readOption(reader, () => Position.read(reader));
    let body: Body;
    if (reader.tag(2) === 0) {
      const count = reader.count();
      const runs: Run[] = [];
      for (let at = 0; at < count; at++) runs.push(Run.read(reader));
      body = { kind: "leaf", runs };
    } else {
      const count = reader.count();
      const children: Child[] = [];
      for (let at = 0; at < count; at++) {
        const key = Key.read(reader);
        const summary = Summary.read(reader);
        children.push(new Child(key, summary, Lazy.read(reader)));
      }
      body = { kind: "branch", children };
    }
    reader.finish();
    return new OrderPage(position, parent, body);
  }
}

/** A child as its parent's page names it: its exact key, its summary and the tags pending over it. */
export class Child {
  constructor(
    readonly key: Key,
    readonly summary: Summary,
    readonly lazy: Lazy,
  ) {}
}

/**
 * One item where it stands: the items and visible items before it, its run with every tag over it
 * applied (the tree's own run when no tag is: read, never written), its offset in the run, and its
 * place in the tree (a cursor, good until the next write).
 */
export class Spot implements At {
  #id: Id | undefined;

  constructor(
    readonly total: number,
    readonly visible: number,
    readonly run: Run,
    readonly offset: number,
    /** Its leaf and its run's place there: with `offset`, the cursor. */
    readonly leaf: number,
    readonly span: number,
    /** The tags over its leaf. */
    readonly lazy: Lazy,
  ) {}

  get item(): number {
    return this.offset;
  }

  get id(): Id {
    this.#id ??= this.offset === 0 ? this.run.first : this.run.first.add(this.offset);
    return this.#id;
  }

  get depth(): number {
    return this.run.depth + this.offset;
  }

  /** The tag that placed the item. */
  get tag(): Tag {
    return this.run.tag(this.offset);
  }

  /** The item's parent: its run's parent for the first item, the item before it otherwise. */
  get parent(): Id | undefined {
    return this.offset === 0 ? this.run.parent : this.run.first.add(this.offset - 1);
  }

  /** The same item with its depth shifted by `by` (a branch segment's), its run copied to move. */
  shift(by: number): Spot {
    if (by === 0) return this;
    const run = this.run.clone();
    const depth = run.depth + by;
    run.depth = depth < 0 || depth > DEEPEST ? 0 : depth;
    return new Spot(this.total, this.visible, run, this.offset, this.leaf, this.span, this.lazy);
  }
}

/** Each run's first id, and the leaf holding it: one writer's clocks at a time. */
export class Ids implements Index<Id> {
  readonly #writers: Map<string, Starts>;

  constructor(writers = new Map<string, Starts>()) {
    this.#writers = writers;
  }

  #starts(id: Id): Starts {
    let starts = this.#writers.get(id.writer.hex);
    if (starts === undefined) {
      starts = new Starts();
      this.#writers.set(id.writer.hex, starts);
    }
    return starts;
  }

  floor(key: Id): number | undefined {
    return this.#writers.get(key.writer.hex)?.floor(key.clock);
  }

  set(key: Id, leaf: number): void {
    this.#starts(key).set(key.clock, leaf);
  }

  refile(key: Id, last: Id, leaf: number): void {
    this.#starts(key).refile(key.clock, last.clock, leaf);
  }

  unfile(key: Id, last: Id): void {
    this.#writers.get(key.writer.hex)?.unfile(key.clock, last.clock);
  }

  clone(): Ids {
    return new Ids(new Map([...this.#writers].map(([writer, starts]) => [writer, starts.clone()])));
  }
}

const RUNS: Kind<Run, Summary, Lazy, Id> = {
  cap: CAP,
  tagged: true,
  key: (run) => run.first,
  last: (run) => run.last,
  len: (run) => run.len,
  offset: (run, key) => run.offset(key),
  split: (run, at) => run.split(at),
  continues: (run, next) => run.joins(next),
  absorb(run, next) {
    run.absorb(next);
  },
  copy: (run) => run.clone(),
  load(into, run) {
    into.load(run);
  },
  assign(into, from) {
    into.assign(from);
  },
  zero: () => new Summary(),
  add(into, other) {
    into.add(other);
  },
  items: (sum) => sum.total,
  none: () => new Lazy(),
  copyTag: (lazy) => lazy.clone(),
  empty: (lazy) => lazy.empty,
  absorbTag(lazy, outer) {
    lazy.absorb(outer);
  },
  apply(lazy, run) {
    lazy.apply(run);
  },
  cover(lazy, sum) {
    sum.cover(lazy);
  },
  index: () => new Ids(),
};

type Runs = Tree<Run, Summary, Lazy, Id>;

/** A slot's level and the item its position is anchored on: what its parent's page names. */
interface Under {
  readonly level: number;
  readonly anchor: Id;
}

/** A slot's last page: its key, the item its position is anchored on, and the parent it named. */
interface Stored {
  readonly key: Key;
  readonly anchor: Id;
  readonly under: Under | undefined;
}

const sameUnder = (a: Under | undefined, b: Under | undefined): boolean =>
  a === undefined
    ? b === undefined
    : b !== undefined && a.level === b.level && a.anchor.equals(b.anchor);

const leafSlot = (handle: number): Slot => ({ leaf: true, handle });
const nodeSlot = (handle: number): Slot => ({ leaf: false, handle });

/** The item a page's position is anchored on. */
function anchorOf(position: Position): Id {
  const anchor = Id.decode(position.anchor);
  if (anchor === undefined)
    throw new EmbeddedInvariantError("sequence: an order page anchored on no id");
  return anchor;
}

/** One container's order tree. */
export class Order {
  #tree: Runs;
  #leaves: (Stored | undefined)[] = [];
  #nodes: (Stored | undefined)[] = [];
  /** The slot each stored position names. */
  #where = new Map<string, Slot>();
  /** Whether a clone shares the records of the pages last written, so a write copies them. */
  #shared = false;
  /** The top as last opened or persisted, which a version that loaded nothing keeps. */
  #top: Child | undefined;

  constructor(
    public container = 0,
    readonly locator?: Locator,
  ) {
    this.#tree = new Tree(RUNS);
  }

  clone(): Order {
    const out = new Order(this.container, this.locator);
    out.#tree = this.#tree.clone();
    out.#leaves = this.#leaves;
    out.#nodes = this.#nodes;
    out.#where = this.#where;
    out.#top = this.#top;
    out.#shared = true;
    this.#shared = true;
    return out;
  }

  get total(): number {
    return this.#tree.total().total;
  }

  get visible(): number {
    return this.#tree.total().visible;
  }

  /** Nodes walks stepped onto so far. */
  get reads(): number {
    return this.#tree.steps;
  }

  /** The tree's height in levels, its leaves one. */
  get height(): number {
    return this.#tree.height();
  }

  /**
   * The item at `at` with every tag over it applied, given the sum before its run and the tags
   * over its leaf.
   */
  #spot(at: At, before: Summary, lazy: Lazy): Spot {
    const held = this.#tree.span(at);
    let run = held;
    if (!lazy.empty) {
      run = held.clone();
      lazy.apply(run);
    }
    const offset = at.item;
    return new Spot(
      before.total + offset,
      before.visible + (run.visible ? offset : 0),
      run,
      offset,
      at.leaf,
      at.span,
      lazy,
    );
  }

  /**
   * The first position in `cursor.total + 1..to` whose run `hit` accepts: a scan of the cursor's
   * leaf, then a descent from where it ends.
   */
  findFrom(
    cursor: Spot,
    to: number,
    test: (summary: Summary) => boolean,
    hit: (run: Run) => boolean,
  ): number | undefined {
    const units = this.#tree.leaf(cursor.leaf);
    let position = cursor.total + 1;
    let first = cursor.offset + 1;
    for (let index = cursor.span; index < units.length; index++) {
      const unit = units[index] as Run;
      if (position >= to) return undefined;
      if (first < unit.len) {
        let found: boolean;
        if (cursor.lazy.empty) found = hit(unit);
        else {
          const run = unit.clone();
          cursor.lazy.apply(run);
          found = hit(run);
        }
        if (found) return position;
        position += unit.len - first;
      }
      first = 0;
    }
    return this.find(position, to, test, hit, false);
  }

  /** The item at `total`, past the cursor: read off the cursor's leaf when it holds it. */
  seekFrom(cursor: Spot, total: number): Spot | undefined {
    const units = this.#tree.leaf(cursor.leaf);
    let position = cursor.total - cursor.offset;
    let visible = cursor.visible - (cursor.run.visible ? cursor.offset : 0);
    for (let index = cursor.span; index < units.length; index++) {
      const unit = units[index] as Run;
      const len = unit.len;
      if (total < position + len) {
        if (total <= cursor.total) break;
        let run = unit;
        if (!cursor.lazy.empty) {
          run = unit.clone();
          cursor.lazy.apply(run);
        }
        const offset = total - position;
        return new Spot(
          total,
          visible + (run.visible ? offset : 0),
          run,
          offset,
          cursor.leaf,
          index,
          cursor.lazy,
        );
      }
      let shown: boolean;
      if (cursor.lazy.empty) shown = unit.visible;
      else {
        const run = unit.clone();
        cursor.lazy.apply(run);
        shown = run.visible;
      }
      if (shown) visible += len;
      position += len;
    }
    return this.seek(total);
  }

  /** The item at `total`. */
  seek(total: number): Spot | undefined {
    const found = this.#tree.seek(totalOf, total);
    return found === undefined ? undefined : this.#spot(found, found.before, found.tag);
  }

  /** The `rank`-th visible item. */
  seekVisible(rank: number): Spot | undefined {
    const found = this.#tree.seek(visibleOf, rank);
    return found === undefined ? undefined : this.#spot(found, found.before, found.tag);
  }

  /** Visible items before position `total`. */
  visibleBefore(total: number): number {
    return this.seek(total)?.visible ?? this.visible;
  }

  /**
   * Where `id` stands: through the index of the leaves loaded, else the leaf the locator names,
   * and the walk up the parents.
   */
  locate(id: Id): Spot | undefined {
    const at = this.#tree.find(id);
    if (at === undefined) {
      const position = this.locator?.leaf(this.container, id);
      if (position === undefined) return undefined;
      const slot = this.#where.get(position.key);
      if (slot === undefined) throw new EmbeddedUnloadedError(Need.leaf(position));
      // A leaf the tree holds loaded that the index did not find the id in holds it no longer.
      if (slot.leaf) this.#tree.leaf(slot.handle);
      return undefined;
    }
    const found = this.#tree.prefix(at);
    return this.#spot(at, found.before, found.tag);
  }

  /** Whether the tree holds the page at a stored position loaded. */
  knows(position: Position): boolean {
    const slot = this.#where.get(position.key);
    return slot !== undefined && this.#tree.loaded(slot);
  }

  /** Fill the unloaded slot at `key`'s position with its page. Nothing any read answers changes. */
  load(page: OrderPage, key: Key): void {
    const slot = this.#where.get(key.position.key);
    if (slot === undefined || this.#tree.loaded(slot)) return;
    const body = page.body;
    if (body.kind === "leaf") {
      this.#tree.fill(
        slot.handle,
        body.runs.map((run) => run.clone()),
      );
      return;
    }
    const level = page.position.level;
    const leaves = level === 1;
    const children = this.#tree.fillNode(
      slot.handle,
      body.children.map((child) => child.summary.clone()),
      body.children.map((child) => child.lazy.clone()),
      leaves,
      body.children.map((child) => Need.page(child.key)),
    );
    const under = { level, anchor: anchorOf(page.position) };
    children.forEach((handle, at) => {
      const child = body.children[at];
      if (child === undefined) return;
      const position = child.key.position;
      this.#keep(leaves ? leafSlot(handle) : nodeSlot(handle), {
        key: child.key,
        anchor: anchorOf(position),
        under,
      });
    });
  }

  /**
   * The first position in `from..to` whose run `hit` accepts, descending only into subtrees whose
   * summary `test` accepts. With `starts`, a run the range enters in its middle is passed over.
   */
  find(
    from: number,
    to: number,
    test: (summary: Summary) => boolean,
    hit: (run: Run) => boolean,
    starts: boolean,
  ): number | undefined {
    return this.#tree.search(from, to, test, hit, starts);
  }

  /** The end of the subtree of the item at `spot`: the first run that starts after it no deeper. */
  end(spot: Spot): number {
    const depth = spot.depth;
    return (
      this.find(
        spot.total + 1,
        this.total,
        (summary) => summary.depth <= depth,
        (run) => run.depth <= depth,
        true,
      ) ?? this.total
    );
  }

  /** The first position at or after `from` that no drop took out (FIX 2's read-through). */
  undropped(from: number): number {
    return (
      this.find(
        from,
        this.total,
        (summary) => summary.undropped > 0,
        (run) => run.dropped === undefined,
        false,
      ) ?? this.total
    );
  }

  /**
   * Insert `run` right after the item `after` names (the container's start when none): a cursor a
   * read of this version made.
   */
  insertAfter(after: Spot | undefined, run: Run): void {
    this.#tree.insert(after === undefined ? this.#tree.start() : this.#tree.after(after), run);
  }

  tag(from: number, to: number, lazy: Lazy): void {
    this.#tree.write(from, to, { kind: "tag", tag: lazy });
  }

  update(from: number, to: number, change: (run: Run) => void): void {
    this.#tree.write(from, to, { kind: "change", change });
  }

  remove(from: number, to: number): void {
    this.#tree.write(from, to, { kind: "remove" });
  }

  /** Every run in order, each with the tags over it applied: a whole-tree walk. */
  runs(): Run[] {
    return this.#tree.runs();
  }

  #position(level: number, anchor: Id): Position {
    return new Position("order", this.container, level, anchor.bytes);
  }

  #stored(slot: Slot): Stored | undefined {
    return (slot.leaf ? this.#leaves : this.#nodes)[slot.handle];
  }

  #keep(slot: Slot, stored: Stored | undefined): void {
    if (this.#shared) {
      this.#leaves = [...this.#leaves];
      this.#nodes = [...this.#nodes];
      this.#where = new Map(this.#where);
      this.#shared = false;
    }
    const table = slot.leaf ? this.#leaves : this.#nodes;
    while (table.length <= slot.handle) table.push(undefined);
    const old = table[slot.handle]?.key.position.key;
    if (old !== undefined) {
      const held = this.#where.get(old);
      if (held !== undefined && held.leaf === slot.leaf && held.handle === slot.handle)
        this.#where.delete(old);
    }
    table[slot.handle] = stored;
    if (stored !== undefined) this.#where.set(stored.key.position.key, slot);
  }

  /**
   * The item a slot's position is anchored on: the one its last page was, while it still holds it,
   * else its first item.
   */
  #anchor(slot: Slot): Id | undefined {
    const held = this.#stored(slot)?.anchor;
    if (!this.#tree.dirty(slot) && held !== undefined) return held;
    if (slot.leaf) {
      const units = this.#tree.leaf(slot.handle);
      if (held !== undefined && units.some((run) => run.offset(held) !== undefined)) return held;
      return units[0]?.first;
    }
    const branch = this.#tree.node(slot.handle);
    let first: Id | undefined;
    for (const child of branch.children) {
      const anchor = this.#anchor(branch.leaves ? leafSlot(child) : nodeSlot(child));
      if (anchor !== undefined && held !== undefined && anchor.equals(held)) return held;
      first ??= anchor;
    }
    return first;
  }

  /**
   * Write every node changed since the last persist as a page at the store's version, and retire
   * the pages the tree stopped holding: the tree's top as its parent would name it. A node it
   * must write that stands unloaded (one whose parent's position moved) is a `Need`, raised before
   * anything is written.
   */
  persist(nodes: Nodes): Child | undefined {
    const root = nodeSlot(this.#tree.root);
    if (!this.#tree.loaded(root)) return this.#top;
    const level = this.#tree.height() - 1;
    this.#check(root, level, undefined);
    for (const slot of this.#tree.freed()) {
      const stored = this.#stored(slot);
      if (stored !== undefined) {
        nodes.retire(stored.key);
        this.#keep(slot, undefined);
      }
    }
    const total = this.#tree.total();
    if (total.total === 0) {
      this.#top = undefined;
      return undefined;
    }
    const key = this.#store(nodes, root, level, undefined);
    this.#top = new Child(key, total.clone(), this.#tree.tag.clone());
    return this.#top;
  }

  /** Whether `slot`'s last page still stands for it under `parent`. */
  #kept(slot: Slot, anchor: Id, parent: Under | undefined): Stored | undefined {
    const stored = this.#stored(slot);
    return stored !== undefined &&
      !this.#tree.dirty(slot) &&
      stored.anchor.equals(anchor) &&
      sameUnder(stored.under, parent)
      ? stored
      : undefined;
  }

  /** Raise the `Need` of the first node `#store` would write that stands unloaded. */
  #check(slot: Slot, level: number, parent: Under | undefined): void {
    const anchor = this.#anchor(slot);
    if (anchor === undefined || this.#kept(slot, anchor, parent) !== undefined) return;
    if (slot.leaf) {
      this.#tree.leaf(slot.handle);
      return;
    }
    const branch = this.#tree.node(slot.handle);
    for (const child of branch.children)
      this.#check(branch.leaves ? leafSlot(child) : nodeSlot(child), level - 1, {
        level,
        anchor,
      });
  }

  #store(nodes: Nodes, slot: Slot, level: number, parent: Under | undefined): Key {
    const anchor = this.#anchor(slot);
    if (anchor === undefined)
      throw new EmbeddedInvariantError("sequence: an order node with no item to anchor on");
    const kept = this.#kept(slot, anchor, parent);
    if (kept !== undefined) return kept.key;
    let body: Body;
    if (slot.leaf)
      body = { kind: "leaf", runs: this.#tree.leaf(slot.handle).map((run) => run.clone()) };
    else {
      const branch = this.#tree.node(slot.handle);
      const leaves = branch.leaves;
      const held = branch.children.map(
        (child, at) =>
          [child, (branch.sums[at] as Summary).clone(), (branch.tags[at] as Lazy).clone()] as const,
      );
      const children: Child[] = [];
      for (const [child, summary, lazy] of held) {
        const key = this.#store(nodes, leaves ? leafSlot(child) : nodeSlot(child), level - 1, {
          level,
          anchor,
        });
        children.push(new Child(key, summary, lazy));
      }
      body = { kind: "branch", children };
    }
    const page = new OrderPage(
      this.#position(level, anchor),
      parent === undefined ? undefined : this.#position(parent.level, parent.anchor),
      body,
    );
    const key = nodes.write(page);
    const old = this.#stored(slot)?.key;
    if (old !== undefined && old.key !== key.key) nodes.retire(old);
    this.#keep(slot, { key, anchor, under: parent });
    this.#tree.clean(slot);
    return key;
  }

  /**
   * The tree a version's top names, every node unloaded until a read steps into it; `locator`
   * places the ids no loaded leaf holds.
   */
  static open(container: number, top: Child | undefined, locator?: Locator): Order {
    const order = new Order(container, locator);
    if (top === undefined) return order;
    const position = top.key.position;
    order.#tree = Tree.unloaded(RUNS, Need.page(top.key), top.lazy.clone(), position.level + 1);
    order.#top = top;
    order.#keep(nodeSlot(order.#tree.root), {
      key: top.key,
      anchor: anchorOf(position),
      under: undefined,
    });
    return order;
  }
}

const totalOf = (sum: Summary): number => sum.total;
const visibleOf = (sum: Summary): number => sum.visible;
