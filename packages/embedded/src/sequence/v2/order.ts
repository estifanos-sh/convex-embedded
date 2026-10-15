/**
 * A sequence container's order tree (architecture v2 §3.1): every placement, live and tombstoned,
 * in the shared order, held as a counted B-tree of runs in pre-order of the origin tree. Sibling
 * order is the sequence itself: a canonical insert goes right after its visible left, which is
 * where a newest child sits, and a purge removes a run in place, so its children keep the slot
 * inherited keys kept for them. Every node is a versioned row at its position; a write path-copies
 * the nodes it changes and pushes a lazy tag down only along that path.
 * `crates/sequence/src/v2/order.rs` is the same.
 */
import { EmbeddedInvariantError } from "../../lib/error";
import { Id } from "../id";
import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import { Codec } from "./codec";
import { Run } from "./run";
import { Key, type Nodes, type Page, Pages, Position } from "./store";
import { Lazy, Summary } from "./summary";
import type { Tag } from "./tag";

/** Runs a leaf holds, and entries a branch holds, before it splits. */
export const CAP = 32;

export type Body =
  | { readonly kind: "leaf"; readonly runs: Run[] }
  | { readonly kind: "branch"; readonly children: Child[] };

export class OrderPage {
  readonly tree = "order";

  constructor(
    readonly position: Position,
    /** The parent node's position, which the head's upward walks follow. */
    readonly parent: Position | undefined,
    readonly body: Body,
  ) {}

  clone(): OrderPage {
    return new OrderPage(this.position, this.parent, clone(this.body));
  }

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

/** A child as its parent names it: its exact key, its summary and the tags pending over it. */
export class Child {
  constructor(
    public key: Key,
    public summary: Summary,
    public lazy: Lazy,
  ) {}

  clone(): Child {
    return new Child(this.key, this.summary.clone(), this.lazy.clone());
  }
}

/**
 * One item where it stands: the items and visible items before it, its run with every tag over it
 * applied, and its offset in the run.
 */
export class Spot {
  constructor(
    readonly total: number,
    readonly visible: number,
    readonly run: Run,
    readonly offset: number,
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

/** What a write does over a range of positions. */
export type Act =
  /** Place runs before the position. */
  | { readonly kind: "insert"; runs: Run[] }
  /** Leave a tag over the range: on the covering nodes, materialized only at its ends. */
  | { readonly kind: "lazy"; readonly lazy: Lazy }
  /** Change every run of the range, its ends split off. */
  | { readonly kind: "update"; readonly change: (run: Run) => void }
  | { readonly kind: "remove" };

function read(nodes: Nodes, key: Key): OrderPage {
  return Pages.order(nodes.read(key));
}

function clone(body: Body): Body {
  return body.kind === "leaf"
    ? { kind: "leaf", runs: body.runs.map((run) => run.clone()) }
    : { kind: "branch", children: body.children.map((child) => child.clone()) };
}

/** Push `lazy` one level down into a page's body. */
function push(body: Body, lazy: Lazy): void {
  if (lazy.empty) return;
  if (body.kind === "leaf") for (const run of body.runs) lazy.apply(run);
  else
    for (const child of body.children) {
      child.lazy.absorb(lazy);
      child.summary = child.summary.under(lazy);
    }
}

/** The order page at `key`, owned by a writer about to replace it. */
function owned(nodes: Nodes, key: Key): OrderPage {
  return Pages.order(nodes.take(key));
}

/** `items` cut into the balanced chunks `chunks` names. */
function parts<T>(items: T[]): T[][] {
  const bounds = chunks(items.length);
  if (bounds.length === 1) return [items];
  return bounds.map(([start, end]) => items.slice(start, end));
}

/** Ensure a run starts at `at` (relative to the leaf); answers that run's index. */
function cut(runs: Run[], at: number): number {
  let start = 0;
  for (let index = 0; index < runs.length; index++) {
    const run = runs[index];
    if (run === undefined) break;
    if (at === start) return index;
    if (at < start + run.len) {
      runs.splice(index + 1, 0, run.split(at - start));
      return index + 1;
    }
    start += run.len;
  }
  return runs.length;
}

function join(runs: Run[]): void {
  let index = 0;
  for (;;) {
    const run = runs[index];
    const next = runs[index + 1];
    if (run === undefined || next === undefined) return;
    if (run.joins(next)) {
      runs.splice(index + 1, 1);
      run.absorb(next);
    } else index += 1;
  }
}

/** Balanced chunks of at most `CAP` (one chunk when it fits). */
function chunks(len: number): (readonly [number, number])[] {
  const count = Math.max(Math.ceil(len / CAP), 1);
  const out: (readonly [number, number])[] = [];
  let start = 0;
  for (let chunk = 0; chunk < count; chunk++) {
    const end = Math.floor((len * (chunk + 1)) / count);
    out.push([start, end]);
    start = end;
  }
  return out;
}

/** One container's order tree, by its top. */
export class Order {
  constructor(
    readonly container: number,
    public top?: Child,
  ) {}

  get total(): number {
    return this.top?.summary.total ?? 0;
  }

  get visible(): number {
    return this.top?.summary.visible ?? 0;
  }

  #position(level: number, anchor: Uint8Array): Position {
    return new Position("order", this.container, level, anchor);
  }

  /** The item at `total`. */
  seek(nodes: Nodes, total: number): Spot | undefined {
    const top = this.top;
    if (top === undefined || total >= top.summary.total) return undefined;
    const lazy = top.lazy.clone();
    let key = top.key;
    let left = total;
    let visible = 0;
    for (;;) {
      const body = read(nodes, key).body;
      if (body.kind === "branch") {
        let found: Child | undefined;
        for (const child of body.children) {
          if (left < child.summary.total) {
            found = child;
            break;
          }
          left -= child.summary.total;
          if (!lazy.hides) visible += child.summary.under(lazy).visible;
        }
        if (found === undefined)
          throw new EmbeddedInvariantError("sequence: an order branch short of its count");
        lazy.absorb(found.lazy);
        key = found.key;
      } else {
        for (const run of body.runs) {
          if (left < run.len) {
            const held = run.clone();
            lazy.apply(held);
            if (held.visible) visible += left;
            return new Spot(total, visible, held, left);
          }
          left -= run.len;
          if (run.visible && !lazy.hides) visible += run.len;
        }
        throw new EmbeddedInvariantError("sequence: an order leaf short of its count");
      }
    }
  }

  /** The `rank`-th visible item. */
  seekVisible(nodes: Nodes, rank: number): Spot | undefined {
    const top = this.top;
    if (top === undefined || rank >= top.summary.visible) return undefined;
    const lazy = top.lazy.clone();
    let key = top.key;
    let left = rank;
    let total = 0;
    for (;;) {
      const body = read(nodes, key).body;
      if (body.kind === "branch") {
        let found: Child | undefined;
        for (const child of body.children) {
          const visible = child.summary.under(lazy).visible;
          if (left < visible) {
            found = child;
            break;
          }
          left -= visible;
          total += child.summary.total;
        }
        if (found === undefined)
          throw new EmbeddedInvariantError("sequence: an order branch short of its visible count");
        lazy.absorb(found.lazy);
        key = found.key;
      } else {
        for (const run of body.runs) {
          if (run.visible && !lazy.hides) {
            if (left < run.len) {
              const held = run.clone();
              lazy.apply(held);
              return new Spot(total + left, rank, held, left);
            }
            left -= run.len;
          }
          total += run.len;
        }
        throw new EmbeddedInvariantError("sequence: an order leaf short of its visible count");
      }
    }
  }

  /** Visible items before position `total`. */
  visibleBefore(nodes: Nodes, total: number): number {
    return this.seek(nodes, total)?.visible ?? this.visible;
  }

  /** Where `id` stands, through the id index and the head's upward walk. */
  locate(nodes: Nodes, id: Id): Spot | undefined {
    const top = this.top;
    if (top === undefined) return undefined;
    const leaf = nodes.piece(this.container, id);
    if (leaf === undefined) return undefined;
    const key = nodes.current(leaf);
    if (key === undefined)
      throw new EmbeddedInvariantError("sequence: an indexed order leaf the store does not hold");
    const page = read(nodes, key);
    if (page.body.kind !== "leaf")
      throw new EmbeddedInvariantError("sequence: the id index names an order branch");
    let total = 0;
    let visible = 0;
    let found: readonly [Run, number] | undefined;
    for (const run of page.body.runs) {
      const offset = run.offset(id);
      if (offset !== undefined) {
        found = [run.clone(), offset];
        break;
      }
      total += run.len;
      if (run.visible) visible += run.len;
    }
    if (found === undefined)
      throw new EmbeddedInvariantError("sequence: an indexed id its order leaf does not hold");
    const [run, offset] = found;
    total += offset;
    if (run.visible) visible += offset;
    const lazy = new Lazy();
    let position = page.position;
    let parent = page.parent;
    while (parent !== undefined) {
      const at = nodes.current(parent);
      if (at === undefined)
        throw new EmbeddedInvariantError("sequence: an order parent the store does not hold");
      const page = read(nodes, at);
      if (page.body.kind !== "branch")
        throw new EmbeddedInvariantError("sequence: an order parent that is a leaf");
      const before = new Summary();
      let entry: Child | undefined;
      for (const child of page.body.children) {
        if (child.key.position.equals(position)) {
          entry = child;
          break;
        }
        before.add(child.summary);
      }
      if (entry === undefined)
        throw new EmbeddedInvariantError("sequence: an order parent that does not name its child");
      if (entry.lazy.hides) visible = 0;
      lazy.absorb(entry.lazy);
      total += before.total;
      visible += before.visible;
      position = page.position;
      parent = page.parent;
    }
    if (!position.equals(top.key.position))
      throw new EmbeddedInvariantError("sequence: an upward walk that ends off the top");
    if (top.lazy.hides) visible = 0;
    lazy.absorb(top.lazy);
    lazy.apply(run);
    return new Spot(total, visible, run, offset);
  }

  /**
   * The first position in `from..to` whose run `hit` accepts, descending only into subtrees whose
   * summary `test` accepts. With `starts`, a run the range enters in its middle is passed over.
   */
  find(
    nodes: Nodes,
    from: number,
    until: number,
    test: (summary: Summary) => boolean,
    hit: (run: Run) => boolean,
    starts: boolean,
  ): number | undefined {
    const top = this.top;
    if (top === undefined) return undefined;
    const to = Math.min(until, top.summary.total);
    if (from >= to || !test(top.summary)) return undefined;
    return Order.#search(nodes, top, new Lazy(), 0, from, to, test, hit, starts);
  }

  static #search(
    this: void,
    nodes: Nodes,
    child: Child,
    outer: Lazy,
    start: number,
    from: number,
    to: number,
    test: (summary: Summary) => boolean,
    hit: (run: Run) => boolean,
    starts: boolean,
  ): number | undefined {
    const lazy = child.lazy.clone();
    lazy.absorb(outer);
    const body = read(nodes, child.key).body;
    let at = start;
    if (body.kind === "branch") {
      for (const entry of body.children) {
        const end = at + entry.summary.total;
        if (end > from && at < to && test(entry.summary.under(lazy))) {
          const found = Order.#search(nodes, entry, lazy, at, from, to, test, hit, starts);
          if (found !== undefined) return found;
        }
        at = end;
        if (at >= to) break;
      }
    } else {
      for (const run of body.runs) {
        const end = at + run.len;
        if (end > from && at < to && !(starts && at < from)) {
          let found: boolean;
          if (lazy.empty) found = hit(run);
          else {
            const held = run.clone();
            lazy.apply(held);
            found = hit(held);
          }
          if (found) return Math.max(at, from);
        }
        at = end;
        if (at >= to) break;
      }
    }
    return undefined;
  }

  /** The end of the subtree of the item at `spot`: the first run that starts after it no deeper than it. */
  end(nodes: Nodes, spot: Spot): number {
    const depth = spot.depth;
    return (
      this.find(
        nodes,
        spot.total + 1,
        this.total,
        (summary) => summary.depth <= depth,
        (run) => run.depth <= depth,
        true,
      ) ?? this.total
    );
  }

  /** The first position at or after `from` that no drop took out (FIX 2's read-through). */
  undropped(nodes: Nodes, from: number): number {
    return (
      this.find(
        nodes,
        from,
        this.total,
        (summary) => summary.undropped > 0,
        (run) => run.dropped === undefined,
        false,
      ) ?? this.total
    );
  }

  insert(nodes: Nodes, at: number, runs: Run[]): void {
    this.#act(nodes, at, at, { kind: "insert", runs });
  }

  tag(nodes: Nodes, from: number, to: number, lazy: Lazy): void {
    this.#act(nodes, from, to, { kind: "lazy", lazy });
  }

  update(nodes: Nodes, from: number, to: number, change: (run: Run) => void): void {
    this.#act(nodes, from, to, { kind: "update", change });
  }

  remove(nodes: Nodes, from: number, to: number): void {
    this.#act(nodes, from, to, { kind: "remove" });
  }

  #act(nodes: Nodes, from: number, to: number, act: Act): void {
    const top = this.top;
    if (top === undefined) {
      if (act.kind === "insert") {
        const runs = act.runs;
        act.runs = [];
        if (runs.length > 0) this.#grow(nodes, this.#leaves(nodes, undefined, undefined, runs, []));
      }
      return;
    }
    if (act.kind === "lazy" && from === 0 && to >= top.summary.total) {
      const held = top.clone();
      held.lazy.absorb(act.lazy);
      held.summary = held.summary.under(act.lazy);
      this.top = held;
      return;
    }
    if (from >= to && act.kind !== "insert") return;
    this.#grow(nodes, this.#visit(nodes, top, from, to, act, undefined));
  }

  /**
   * Make `out`, what replaced the top, the tree's top: a new branch over several, and the lone
   * child of a branch top in its place.
   */
  #grow(nodes: Nodes, made: Child[]): void {
    let out = made;
    for (;;) {
      if (out.length === 0) {
        this.top = undefined;
        return;
      }
      if (out.length === 1) break;
      out = this.#branches(nodes, undefined, undefined, out);
    }
    let top = out[0];
    if (top === undefined) return;
    for (;;) {
      const body = read(nodes, top.key).body;
      const only =
        body.kind === "branch" && body.children.length === 1 ? body.children[0] : undefined;
      if (only === undefined) break;
      const child = only.clone();
      child.lazy.absorb(top.lazy);
      child.summary = child.summary.under(top.lazy);
      nodes.take(top.key);
      child.key = Order.#reparent(nodes, child.key, undefined);
      top = child;
    }
    if (read(nodes, top.key).parent !== undefined)
      top.key = Order.#reparent(nodes, top.key, undefined);
    this.top = top;
  }

  static #reparent(this: void, nodes: Nodes, key: Key, parent: Position | undefined): Key {
    const held = read(nodes, key).parent;
    if (held === undefined ? parent === undefined : held.equals(parent)) return key;
    const page = owned(nodes, key);
    return nodes.write(new OrderPage(page.position, parent, page.body));
  }

  #visit(
    nodes: Nodes,
    child: Child,
    from: number,
    to: number,
    act: Act,
    parent: Position | undefined,
  ): Child[] {
    const { position, body } = owned(nodes, child.key);
    push(body, child.lazy);
    if (body.kind === "leaf") {
      const runs = body.runs;
      const inserted: (readonly [Id, number])[] = [];
      const removed: (readonly [Id, number])[] = [];
      if (act.kind === "insert") {
        const at = cut(runs, from);
        for (const run of act.runs) inserted.push([run.first, run.len]);
        const fresh = act.runs;
        act.runs = [];
        runs.splice(at, 0, ...fresh);
      } else {
        const start = cut(runs, from);
        const end = cut(runs, to);
        if (act.kind === "lazy") for (const run of runs.slice(start, end)) act.lazy.apply(run);
        else if (act.kind === "update") for (const run of runs.slice(start, end)) act.change(run);
        else for (const run of runs.splice(start, end - start)) removed.push([run.first, run.len]);
      }
      join(runs);
      for (const [first, len] of removed) nodes.unindex(this.container, first, len);
      return this.#leaves(nodes, position, parent, runs, inserted);
    }
    const children = body.children;
    let total = 0;
    for (const entry of children) total += entry.summary.total;
    const last = Math.max(children.length - 1, 0);
    let at = 0;
    let index = 0;
    while (index < children.length) {
      const entry = children[index];
      if (entry === undefined) break;
      const end = at + entry.summary.total;
      const inside =
        act.kind === "insert"
          ? (from >= at && from < end) || (from === total && index === last)
          : end > from && at < to;
      if (!inside) index += 1;
      else if (act.kind === "lazy" && from <= at && end <= to) {
        entry.lazy.absorb(act.lazy);
        entry.summary = entry.summary.under(act.lazy);
        index += 1;
      } else {
        const low = Math.max(from, at) - at;
        const high = Math.max(Math.min(to, end), Math.max(from, at)) - at;
        const out = this.#visit(nodes, entry, low, high, act, position);
        children.splice(index, 1, ...out);
        index += out.length;
      }
      at = end;
      if (act.kind === "insert" && at > from) break;
    }
    return this.#branches(nodes, position, parent, children);
  }

  /**
   * Write `runs` as one leaf, or as several when they outgrow one, keeping `position` on the one
   * that still holds its anchor.
   */
  #leaves(
    nodes: Nodes,
    position: Position | undefined,
    parent: Position | undefined,
    runs: Run[],
    inserted: readonly (readonly [Id, number])[],
  ): Child[] {
    if (runs.length === 0) return [];
    const anchor = position === undefined ? undefined : Id.decode(position.anchor);
    const out: Child[] = [];
    for (const part of parts(runs)) {
      const first = part[0];
      if (first === undefined) continue;
      const keeps = anchor !== undefined && part.some((run) => run.offset(anchor) !== undefined);
      const at = keeps && position !== undefined ? position : this.#position(0, first.first.bytes);
      const summary = new Summary();
      for (const run of part) {
        summary.add(Summary.of(run));
        const fresh = inserted.some(
          ([id, len]) =>
            run.first.writer.equals(id.writer) &&
            run.first.clock < id.clock + len &&
            id.clock < run.first.clock + run.len,
        );
        if (!keeps || fresh) nodes.index(this.container, run.first, run.len, at);
      }
      const key = nodes.write(new OrderPage(at, parent, { kind: "leaf", runs: part }));
      out.push(new Child(key, summary, new Lazy()));
    }
    return out;
  }

  /**
   * Write `children` as one branch, or several, keeping `position` on the one that still names its
   * anchor's child; a branch at a new position takes its children as its own.
   */
  #branches(
    nodes: Nodes,
    position: Position | undefined,
    parent: Position | undefined,
    children: Child[],
  ): Child[] {
    const head = children[0];
    if (head === undefined) return [];
    const level = head.key.position.level + 1;
    const out: Child[] = [];
    for (const part of parts(children)) {
      const first = part[0];
      if (first === undefined) continue;
      const keeps =
        position !== undefined &&
        part.some((child) => Order.#same(child.key.position.anchor, position.anchor));
      const at =
        keeps && position !== undefined
          ? position
          : this.#position(level, first.key.position.anchor);
      if (!keeps) for (const child of part) child.key = Order.#reparent(nodes, child.key, at);
      const summary = Summary.sum(part.map((child) => child.summary));
      const key = nodes.write(new OrderPage(at, parent, { kind: "branch", children: part }));
      out.push(new Child(key, summary, new Lazy()));
    }
    return out;
  }

  static #same(this: void, a: Uint8Array, b: Uint8Array): boolean {
    return a.length === b.length && a.every((byte, at) => byte === b[at]);
  }

  /**
   * Every run in order, each with the tags over it applied: a whole-tree walk, for a snapshot, a
   * reload or a harness's check.
   */
  runs(nodes: Nodes): Run[] {
    const out: Run[] = [];
    if (this.top !== undefined) Order.#collect(nodes, this.top, new Lazy(), out);
    return out;
  }

  static #collect(this: void, nodes: Nodes, child: Child, outer: Lazy, out: Run[]): void {
    const lazy = child.lazy.clone();
    lazy.absorb(outer);
    const body = read(nodes, child.key).body;
    if (body.kind === "branch")
      for (const entry of body.children) Order.#collect(nodes, entry, lazy, out);
    else
      for (const run of body.runs) {
        const held = run.clone();
        lazy.apply(held);
        out.push(held);
      }
  }

  /** Every node of this version with its key, top first: what a whole-version read loads. */
  nodes(nodes: Nodes, out: (readonly [Key, Page])[]): void {
    const stack: Key[] = this.top === undefined ? [] : [this.top.key];
    for (;;) {
      const key = stack.pop();
      if (key === undefined) return;
      const page = read(nodes, key);
      if (page.body.kind === "branch")
        for (const child of page.body.children) stack.push(child.key);
      out.push([key, page]);
    }
  }
}
