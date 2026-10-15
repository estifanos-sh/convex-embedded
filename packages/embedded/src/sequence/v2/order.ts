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
 * nodes changed since as pages, the page codec being only the persistence boundary.
 * `crates/sequence/src/v2/order.rs` is the same.
 */
import { EmbeddedInvariantError } from "../../lib/error";
import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import { Id } from "../id";
import { Starts } from "../starts";
import { type At, type Index, type Kind, type Laid, type Slot, Tree } from "../tree";
import { Codec } from "./codec";
import { Run } from "./run";
import { Key, type Nodes, Pages, Position } from "./store";
import { Lazy, Summary } from "./summary";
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
 * applied, its offset in the run, and its place in the tree (a cursor, good until the next write).
 */
export class Spot {
  constructor(
    readonly total: number,
    readonly visible: number,
    readonly run: Run,
    readonly offset: number,
    readonly at: At,
    /** The tags over its leaf. */
    readonly lazy: Lazy,
  ) {}

  get id(): Id {
    return this.run.first.add(this.offset);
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
}

/** Each run's first id, and the leaf holding it: one writer's clocks at a time. */
class Ids implements Index<Id> {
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
  indexed: true,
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
  sum: (run) => Summary.of(run),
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
  under: (lazy, sum) => (lazy.empty ? sum : sum.under(lazy)),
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

/** One container's order tree. */
export class Order {
  #tree: Runs;
  #leaves: (Stored | undefined)[] = [];
  #nodes: (Stored | undefined)[] = [];
  /** Whether a clone shares the records of the pages last written, so a persist copies them. */
  #shared = false;

  constructor(readonly container = 0) {
    this.#tree = new Tree(RUNS);
  }

  clone(): Order {
    const out = new Order(this.container);
    out.#tree = this.#tree.clone();
    out.#leaves = this.#leaves;
    out.#nodes = this.#nodes;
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
    const run = this.#tree.span(at).clone();
    lazy.apply(run);
    const offset = at.item;
    return new Spot(
      before.total + offset,
      before.visible + (run.visible ? offset : 0),
      run,
      offset,
      at,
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
    const units = this.#tree.leaf(cursor.at.leaf);
    let position = cursor.total + 1;
    let first = cursor.offset + 1;
    for (let index = cursor.at.span; index < units.length; index++) {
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
    const units = this.#tree.leaf(cursor.at.leaf);
    let position = cursor.total - cursor.offset;
    let visible = cursor.visible - (cursor.run.visible ? cursor.offset : 0);
    for (let index = cursor.at.span; index < units.length; index++) {
      const unit = units[index] as Run;
      const len = unit.len;
      if (total < position + len) {
        if (total <= cursor.total) break;
        const run = unit.clone();
        cursor.lazy.apply(run);
        const offset = total - position;
        return new Spot(
          total,
          visible + (run.visible ? offset : 0),
          run,
          offset,
          { leaf: cursor.at.leaf, span: index, item: offset },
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
    return found === undefined ? undefined : this.#spot(found.at, found.before, found.tag);
  }

  /** The `rank`-th visible item. */
  seekVisible(rank: number): Spot | undefined {
    const found = this.#tree.seek(visibleOf, rank);
    return found === undefined ? undefined : this.#spot(found.at, found.before, found.tag);
  }

  /** Visible items before position `total`. */
  visibleBefore(total: number): number {
    return this.seek(total)?.visible ?? this.visible;
  }

  /** Where `id` stands, through the run-start index and the walk up the parents. */
  locate(id: Id): Spot | undefined {
    const at = this.#tree.find(id);
    if (at === undefined) return undefined;
    const [before, lazy] = this.#tree.prefix(at);
    return this.#spot(at, before, lazy);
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
    this.#tree.insert(after === undefined ? this.#tree.start() : this.#tree.after(after.at), run);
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

  /** The visible items `from..to`, as id-consecutive pieces in order: each one's first id and length. */
  pieces(from: number, to: number, out: (first: Id, len: number) => void): void {
    this.#tree.each(visibleOf, from, to, (run, _lazy, offset, count) => {
      out(run.first.add(offset), count);
    });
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
      this.#shared = false;
    }
    const table = slot.leaf ? this.#leaves : this.#nodes;
    while (table.length <= slot.handle) table.push(undefined);
    table[slot.handle] = stored;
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
   * the pages the tree stopped holding: the tree's top as its parent would name it.
   */
  persist(nodes: Nodes): Child | undefined {
    for (const slot of this.#tree.freed()) {
      const stored = this.#stored(slot);
      if (stored !== undefined) {
        nodes.retire(stored.key);
        this.#keep(slot, undefined);
      }
    }
    const total = this.#tree.total();
    if (total.total === 0) return undefined;
    const key = this.#store(nodes, nodeSlot(this.#tree.root), this.#tree.height() - 1, undefined);
    return new Child(key, total.clone(), this.#tree.tag.clone());
  }

  #store(nodes: Nodes, slot: Slot, level: number, parent: Under | undefined): Key {
    const anchor = this.#anchor(slot);
    if (anchor === undefined)
      throw new EmbeddedInvariantError("sequence: an order node with no item to anchor on");
    const stored = this.#stored(slot);
    if (
      stored !== undefined &&
      !this.#tree.dirty(slot) &&
      stored.anchor.equals(anchor) &&
      sameUnder(stored.under, parent)
    )
      return stored.key;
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

  /** The tree a version's top names, read whole from its pages. */
  static open(container: number, nodes: Nodes, top: Child | undefined): Order {
    const order = new Order(container);
    if (top === undefined) return order;
    const shape = new Shape();
    const root = shape.load(nodes, top.key, undefined);
    if (root.leaf) throw new EmbeddedInvariantError("sequence: an order top that is a leaf");
    order.#tree = Tree.assemble(RUNS, shape.leaves, shape.nodes, root.handle, top.lazy.clone());
    order.#leaves = shape.storedLeaves;
    order.#nodes = shape.storedNodes;
    return order;
  }
}

const totalOf = (sum: Summary): number => sum.total;
const visibleOf = (sum: Summary): number => sum.visible;

/** A tree's shape as its pages hold it, read top down. */
class Shape {
  readonly leaves: Run[][] = [];
  readonly nodes: Laid<Summary, Lazy>[] = [];
  readonly storedLeaves: (Stored | undefined)[] = [];
  readonly storedNodes: (Stored | undefined)[] = [];

  load(nodes: Nodes, key: Key, under: Under | undefined): Slot {
    const page = Pages.order(nodes.read(key));
    const anchor = Id.decode(page.position.anchor);
    if (anchor === undefined)
      throw new EmbeddedInvariantError("sequence: an order page anchored on no id");
    const stored: Stored = { key, anchor, under };
    const body = page.body;
    if (body.kind === "leaf") {
      this.leaves.push(body.runs.map((run) => run.clone()));
      this.storedLeaves.push(stored);
      return leafSlot(this.leaves.length - 1);
    }
    const handle = this.nodes.length;
    const laid: Laid<Summary, Lazy> = { children: [], sums: [], tags: [], leaves: false };
    this.nodes.push(laid);
    this.storedNodes.push(stored);
    for (const child of body.children) {
      const slot = this.load(nodes, child.key, { level: page.position.level, anchor });
      if (slot.leaf) laid.leaves = true;
      laid.children.push(slot.handle);
      laid.sums.push(child.summary.clone());
      laid.tags.push(child.lazy.clone());
    }
    return nodeSlot(handle);
  }
}
