/**
 * The TypeScript half of the trees' parity (`crates/bench/src/merge/chunk/trees.rs` is the Rust
 * half, the same harness): a deployment folding rows of tree ops into a router of key chunks under
 * an id index whose entries hold each node's parent and its children's heights, and devices that
 * author every change as a whole-tree write diffed against their view: the same fold, run over the
 * head they last received and their own pending records, so a device mirrors every revert and
 * flip. Every node's value carries a unique identity. The oracle applies each record in commit
 * order by the rules alone, over plain maps: the last committed move stands, a move under the
 * node's own subtree is no work, a drop retracts the subtree, an op on a retracted node is no
 * work, and a record that leaves a node it placed past the tree's levels is undone whole. At every
 * fold: each standing node once, none lost or extra, its parent, key and value as the oracle's,
 * and the fold's flips the oracle's. Every line must match the Rust core's.
 */
import type { Value } from "convex/values";

import {
  EmbeddedInadmissibleError,
  EmbeddedInvariantError,
  errorMessage,
} from "../../src/lib/error";
import { Writer as Bytes } from "../../src/lib/writer";
import type { Writer } from "../../src/sequence/id";
import { Chunk } from "../../src/sequence/chunk/codec";
import { type Bound, Fold, type Next } from "../../src/sequence/chunk/fold";
import { Ids, Index, type Item, ItemId, Node, type Placed } from "../../src/sequence/chunk/items";
import { Author, Element, type Run, Runs } from "../../src/sequence/chunk/key";
import { List } from "../../src/sequence/chunk/list";
import { KeyMaps } from "../../src/sequence/chunk/map";
import type { Counter } from "../../src/sequence/chunk/mint";
import { type Op, Row } from "../../src/sequence/chunk/op";
import { Router } from "../../src/sequence/chunk/router";
import { type Standing, Tree, type Written } from "../../src/sequence/chunk/tree";
import { Writers } from "../../src/sequence/chunk/writers";
import { Seg, type Span, Text } from "../../src/sequence/chunk/text";
import { Values } from "../../src/sequence/values";
import { Random, writer } from "./chunk";
import { DEPLOYMENT, fnv, hex, NONE, same, sameBytes, seeder, Store } from "./chunklists";

/** The values a set writes, `-0` beside `0` and NaN among them, which only their bytes tell
 * apart (docs/spec/fields/kinds.yaml, Diff). */
const PALETTE: readonly number[] = [0, -0, Number.NaN, 1.5, 2.5];

const ROOT = "";

/** A node's value: its identity `n` and two keys a write sets on its own, `a` and `b`. */
const valued = (identity: number): Value => ({ a: 0, b: 0, n: identity });

const sameId = (a: ItemId | undefined, b: ItemId | undefined): boolean =>
  a === undefined ? b === undefined : b !== undefined && a.name === b.name;

const sameSpan = (a: Span, b: Span): boolean => Runs.equal(a.run, b.run) && a.off === b.off;

/** What a tree stands on: its router, chunks, maps and id index. */
interface Parts {
  readonly router: Router;
  readonly store: Store;
  readonly maps: KeyMaps;
  readonly index: Index;
  readonly next: Next;
}

/** `n` nodes in key chunks of `per`: node 0 a root, each later one a root with odds 0.1 and
 * otherwise a child of a random earlier node above the last level, ids the deployment's. */
const seeded = (n: number, per: number, bound: Bound, levels: number, random: Random): Parts => {
  const parents: (number | undefined)[] = [];
  const level: number[] = [];
  for (let at = 0; at < n; at++) {
    let parent: number | undefined;
    if (!(at === 0 || random.next() < 0.1)) {
      const pick = random.below(at);
      parent = (level[pick] ?? levels) < levels ? pick : undefined;
    }
    level.push(parent === undefined ? 1 : (level[parent] ?? 0) + 1);
    parents.push(parent);
  }
  const id = (at: number): ItemId => new ItemId(DEPLOYMENT, at);
  const chunks: Chunk[] = [];
  const entries: Placed[] = [];
  for (let start = 0, at = 0; start < n; start += per, at++) {
    const group = Array.from({ length: Math.min(per, n - start) }, (_, off) => start + off);
    const inc = at + 1;
    const run: Run = [Element.inc(inc)];
    group.forEach((node, off) => {
      const parent = parents[node];
      entries.push({
        id: id(node),
        run,
        off,
        node: new Node(parent === undefined ? undefined : id(parent)),
      });
    });
    const items: Item[] = group.map((node) => ({ id: id(node), value: valued(node) }));
    chunks.push(Chunk.list(inc, new Text([new Seg(run, 0, group.length, "")]), items));
  }
  if (chunks.length === 0) chunks.push(Chunk.list(1, new Text(), []));
  const heights = Array.from({ length: n }, () => 1);
  for (let at = n - 1; at >= 0; at--) {
    const height = heights[at] ?? 1;
    const parent = parents[at];
    if (parent === undefined) continue;
    entries[parent]?.node?.regrown(0, height);
    heights[parent] = Math.max(heights[parent] ?? 1, height + 1);
  }
  const next = { inc: chunks.length };
  const [index, ids] = List.index(entries, bound, next, 0, new ItemId(DEPLOYMENT, 0));
  const store = new Store();
  for (const chunk of chunks) store.chunks.set(chunk.inc, chunk);
  for (const each of ids) store.shelves.set(each.number, each);
  const router = new Router(
    chunks.map((chunk) => ({ inc: chunk.inc, version: 0, chars: chunk.text.chars })),
  );
  return { router, store, maps: new KeyMaps(), index, next };
};

/** The deployment's tree: its router, chunks and id index, folded a round at a time. */
class Field {
  router: Router;
  readonly store: Store;
  readonly maps: KeyMaps;
  index: Index;
  readonly next: Next;
  version = 1;
  rekeys = 0;
  splits = 0;
  documents = 0;
  ops = 0;
  cycles = 0;
  climbed = 0;

  constructor(
    parts: Parts,
    readonly bound: Bound,
    readonly levels: number,
  ) {
    ({ router: this.router, store: this.store, maps: this.maps, index: this.index } = parts);
    this.next = parts.next;
  }

  static plant(this: void, n: number, bound: Bound, levels: number, random: Random): Field {
    return new Field(seeded(n, NONE, bound, levels, random), bound, levels);
  }

  clone(): Field {
    const store = new Store();
    for (const [inc, chunk] of this.store.chunks) store.chunks.set(inc, chunk);
    for (const [number, ids] of this.store.shelves) store.shelves.set(number, ids);
    const out = new Field(
      {
        router: this.router.clone(),
        store,
        maps: this.maps.clone(),
        index: this.index.clone(),
        next: { inc: this.next.inc },
      },
      this.bound,
      this.levels,
    );
    out.version = this.version;
    return out;
  }

  /** One fold over records in commit order, each by its writer of index `own`: whether each was
   * flipped. `bound` none folds as a device's view does, re-keying nothing. */
  fold(
    records: readonly (readonly [number, readonly Op[]])[],
    bound: Bound | undefined,
  ): boolean[] {
    const fold = new Fold(
      "tree",
      this.router.clone(),
      this.maps,
      this.store,
      this.index.clone(),
      this.levels,
    );
    const flipped: boolean[] = [];
    for (const [own, ops] of records) {
      this.ops += ops.length;
      flipped.push(fold.record(ops, [own]) !== undefined);
    }
    const folded = fold.finish(
      bound ?? { bytes: NONE, chars: NONE, runs: NONE },
      this.next,
      this.version,
    );
    this.rekeys += folded.maps.length;
    this.splits += folded.splits;
    this.documents += folded.documents;
    this.cycles += folded.cycles;
    this.climbed += folded.climbed;
    for (const chunk of folded.chunks) this.store.chunks.set(chunk.inc, chunk);
    for (const map of folded.maps) {
      this.store.chunks.delete(map.inc);
      this.maps.insert(map);
    }
    for (const ids of folded.ids) this.store.shelves.set(ids.number, ids);
    this.index = folded.index;
    this.router = folded.router;
    this.version += 1;
    return flipped;
  }

  chunks(): Chunk[] {
    const out: Chunk[] = [];
    for (const entry of this.router.entries) {
      const chunk = this.store.chunks.get(entry.inc);
      if (chunk !== undefined) out.push(chunk);
    }
    return out;
  }

  shelves(): Ids[] {
    const out: Ids[] = [];
    for (const shelf of this.index.shelves) {
      const ids = this.store.shelves.get(shelf.number);
      if (ids !== undefined) out.push(ids);
    }
    return out;
  }

  render(): Standing[] {
    return Tree.render(this.chunks(), this.shelves());
  }

  /** Every chunk and index chunk read back from their bytes to the same bytes. */
  reread(): void {
    for (const chunk of this.chunks()) {
      const bytes = chunk.encode();
      if (!sameBytes(Chunk.decodeList(bytes, chunk.inc).encode(), bytes))
        throw new EmbeddedInvariantError(`chunk ${chunk.inc} read back apart`);
    }
    for (const ids of this.shelves()) {
      const bytes = ids.encode();
      if (!sameBytes(Ids.decode(bytes, ids.number).encode(), bytes))
        throw new EmbeddedInvariantError(`index chunk ${ids.number} read back apart`);
    }
  }

  /** The router's, the directory's, every chunk's and every index chunk's bytes, FNV-1a, and their
   * sums. */
  digest(hash: { value: number }): [number, number] {
    const out = new Bytes();
    this.router.write(out);
    this.index.write(out);
    hash.value = fnv(hash.value, out.finish());
    let [chunks, index] = [0, 0];
    for (const chunk of this.chunks()) {
      const encoded = chunk.encode();
      chunks += encoded.length;
      hash.value = fnv(hash.value, encoded);
    }
    for (const ids of this.shelves()) {
      const encoded = ids.encode();
      index += encoded.length;
      hash.value = fnv(hash.value, encoded);
    }
    return [chunks, index];
  }
}

interface Rec {
  readonly id: number;
  readonly writer: Writer;
  readonly ops: readonly Op[];
  sent: boolean;
}

interface Faults {
  dup: number;
  lost: number;
  extra: number;
  misparented: number;
  misplaced: number;
  wrong: number;
  flips: number;
}

const faultless = (): Faults => ({
  dup: 0,
  lost: 0,
  extra: 0,
  misparented: 0,
  misplaced: 0,
  wrong: 0,
  flips: 0,
});

const sum = (into: Faults, other: Faults): void => {
  into.dup += other.dup;
  into.lost += other.lost;
  into.extra += other.extra;
  into.misparented += other.misparented;
  into.misplaced += other.misplaced;
  into.wrong += other.wrong;
  into.flips += other.flips;
};

const kinds = (f: Faults): boolean[] => [
  f.dup > 0,
  f.lost > 0,
  f.extra > 0,
  f.misparented > 0,
  f.misplaced > 0,
  f.wrong > 0,
  f.flips > 0,
];

/** One node as the oracle holds it: its parent, the key of its last committed placement and its
 * value. */
interface Held {
  readonly parent: ItemId | undefined;
  readonly run: Run;
  readonly off: number;
  readonly value: Value;
}

/** The ids an op may change: its nodes, its node and nothing else. */
const touched = (op: Op, own: number): ItemId[] => {
  switch (op.kind) {
    case "nest":
      return op.items.map((item) => item.id.resolved([own]));
    case "hang":
    case "drop":
    case "set":
      return [op.id.resolved([own])];
    default:
      return [];
  }
};

class Oracle {
  readonly nodes = new Map<string, Held>();
  readonly #children = new Map<string, Set<string>>();
  /** Ops whose node or new parent did not stand. */
  absent = 0;

  seed(field: Field): void {
    for (const node of field.render())
      this.place(node.item.id, {
        parent: node.parent,
        run: node.key.run,
        off: node.key.off,
        value: node.item.value,
      });
  }

  static #key(parent: ItemId | undefined): string {
    return parent?.name ?? ROOT;
  }

  place(id: ItemId, held: Held): void {
    const old = this.nodes.get(id.name);
    if (old !== undefined) this.#children.get(Oracle.#key(old.parent))?.delete(id.name);
    const siblings = this.#children.get(Oracle.#key(held.parent));
    if (siblings === undefined) this.#children.set(Oracle.#key(held.parent), new Set([id.name]));
    else siblings.add(id.name);
    this.nodes.set(id.name, held);
  }

  remove(id: ItemId): void {
    const old = this.nodes.get(id.name);
    if (old === undefined) return;
    this.nodes.delete(id.name);
    this.#children.get(Oracle.#key(old.parent))?.delete(id.name);
  }

  /** `name`'s level when it and every ancestor stand. */
  level(name: string): number | undefined {
    let at: string | undefined = name;
    let level = 0;
    while (at !== undefined) {
      const held = this.nodes.get(at);
      if (held === undefined) return undefined;
      at = held.parent?.name;
      level += 1;
    }
    return level;
  }

  under(node: ItemId, of: ItemId): boolean {
    let at: string | undefined = node.name;
    while (at !== undefined) {
      if (at === of.name) return true;
      at = this.nodes.get(at)?.parent?.name;
    }
    return false;
  }

  height(name: string): number {
    let tallest = 0;
    for (const kid of this.#children.get(name) ?? []) tallest = Math.max(tallest, this.height(kid));
    return 1 + tallest;
  }

  /** One record in commit order: whether it was undone for a node past `levels`. */
  record(ops: readonly Op[], own: number, levels: number): boolean {
    const before = ops
      .flatMap((op) => touched(op, own))
      .map((id) => [id, this.nodes.get(id.name)] as const);
    const absent = this.absent;
    const placed: ItemId[] = [];
    for (const op of ops) this.apply(op, own, placed);
    let deepest = 0;
    for (const id of placed) {
      const level = this.level(id.name);
      if (level !== undefined) deepest = Math.max(deepest, level + this.height(id.name) - 1);
    }
    if (deepest <= levels) return false;
    for (const [id, held] of before.reverse()) {
      if (held === undefined) this.remove(id);
      else this.place(id, held);
    }
    this.absent = absent;
    return true;
  }

  apply(op: Op, own: number, placed: ItemId[]): void {
    switch (op.kind) {
      case "nest": {
        const parent = op.parent?.resolved([own]);
        if (parent !== undefined && this.level(parent.name) === undefined) {
          this.absent += 1;
          return;
        }
        let next = 0;
        for (const span of op.spans) {
          const run = Runs.resolve(span.run, [own]);
          for (let at = 0; at < span.len; at++) {
            const item = op.items[next];
            if (item === undefined) break;
            next += 1;
            const id = item.id.resolved([own]);
            this.place(id, { parent, run, off: span.off + at, value: item.value });
            placed.push(id);
          }
        }
        return;
      }
      case "hang": {
        const id = op.id.resolved([own]);
        const parent = op.parent?.resolved([own]);
        const held = this.level(id.name) === undefined ? undefined : this.nodes.get(id.name);
        const span = op.spans[0];
        if (held === undefined || span === undefined) {
          this.absent += 1;
          return;
        }
        if (parent !== undefined) {
          if (this.level(parent.name) === undefined) {
            this.absent += 1;
            return;
          }
          if (this.under(parent, id)) return;
        }
        this.place(id, {
          parent,
          run: Runs.resolve(span.run, [own]),
          off: span.off,
          value: held.value,
        });
        placed.push(id);
        return;
      }
      case "drop": {
        const id = op.id.resolved([own]);
        if (this.level(id.name) === undefined) this.absent += 1;
        else this.remove(id);
        return;
      }
      case "set": {
        const id = op.id.resolved([own]);
        const held = this.nodes.get(id.name);
        if (this.level(id.name) === undefined || held === undefined) {
          this.absent += 1;
          return;
        }
        this.nodes.set(id.name, { ...held, value: Fold.assign(held.value, op.key, op.value) });
        return;
      }
      default:
    }
  }

  check(field: Field): Faults {
    const faults = faultless();
    const seen = new Set<string>();
    for (const node of field.render()) {
      const name = node.item.id.name;
      if (seen.has(name)) {
        faults.dup += 1;
        continue;
      }
      seen.add(name);
      const held = this.level(name) === undefined ? undefined : this.nodes.get(name);
      if (held === undefined) {
        faults.extra += 1;
        continue;
      }
      if (!sameId(held.parent, node.parent)) faults.misparented += 1;
      const expected = field.maps.current(
        { run: held.run, off: held.off, len: 1 },
        Number.MAX_SAFE_INTEGER,
        new Set(),
      );
      const only = expected[0];
      if (expected.length !== 1 || only === undefined || !sameSpan(only, node.key))
        faults.misplaced += 1;
      if (!same(held.value, node.item.value)) faults.wrong += 1;
    }
    for (const name of this.nodes.keys())
      if (this.level(name) !== undefined && !seen.has(name)) faults.lost += 1;
    return faults;
  }
}

class World {
  readonly writers = new Writers();
  rows: Rec[] = [];
  readonly folded = new Set<number>();
  readonly oracle = new Oracle();
  readonly atFolds = faultless();
  nextRec = 0;
  nextIdentity: number;
  applied = 0;
  flipped = 0;
  /** Nests, hangs, drops and sets folded. */
  readonly kinds = [0, 0, 0, 0];
  writes = 0;
  refused = 0;
  /** Every folded row's bytes, FNV-1a, each read back to the same bytes. */
  rowsHash = 0x811c9dc5;

  constructor(
    readonly tree: Field,
    readonly random: Random,
    readonly refuse: number,
  ) {
    this.writers.admit(seeder());
    this.oracle.seed(tree);
    this.nextIdentity = this.oracle.nodes.size;
  }

  fold(): void {
    const rows = this.rows;
    this.rows = [];
    const owns = rows.map((rec) => this.writers.admit(rec.writer));
    const expected: boolean[] = [];
    rows.forEach((rec, at) => {
      const own = owns[at] ?? 0;
      const bytes = new Row(rec.ops).encode(Row.OWN);
      if (!sameBytes(new Row(Row.decode(bytes, Row.OWN).ops).encode(Row.OWN), bytes))
        throw new EmbeddedInvariantError("a row read back apart");
      this.rowsHash = fnv(this.rowsHash, bytes);
      for (const op of rec.ops) {
        const kind = op.kind === "nest" ? 0 : op.kind === "hang" ? 1 : op.kind === "drop" ? 2 : 3;
        this.kinds[kind] = (this.kinds[kind] ?? 0) + 1;
      }
      expected.push(this.oracle.record(rec.ops, own, this.tree.levels));
    });
    const flipped = this.tree.fold(
      rows.map((rec, at) => [owns[at] ?? 0, rec.ops] as const),
      this.tree.bound,
    );
    const faults = faultless();
    flipped.forEach((fold, at) => {
      faults.flips += Number(fold !== expected[at]);
      this.flipped += Number(fold);
    });
    for (const rec of rows) {
      this.folded.add(rec.id);
      this.applied += 1;
    }
    sum(faults, this.oracle.check(this.tree));
    sum(this.atFolds, faults);
  }
}

interface Drawing {
  readonly id: ItemId | undefined;
  value: Value;
  readonly kids: number[];
}

/** A whole-tree write's nodes as an editable tree: each node's id (none for a new one), value and
 * children, and the roots. */
class Drawn {
  readonly nodes: Drawing[] = [];
  readonly roots: number[] = [];

  constructor(view: readonly Standing[]) {
    const at = new Map<string, number>();
    view.forEach((node, index) => at.set(node.item.id.name, index));
    view.forEach((node, index) => {
      this.nodes.push({ id: node.item.id, value: node.item.value, kids: [] });
      const parent = node.parent === undefined ? undefined : at.get(node.parent.name);
      const kids = parent === undefined ? undefined : this.nodes[parent]?.kids;
      if (kids === undefined) this.roots.push(index);
      else kids.push(index);
    });
  }

  /** Every standing node, in pre-order, with its parent and its level. */
  order(): [number, number | undefined, number][] {
    const out: [number, number | undefined, number][] = [];
    const stack: [number, number | undefined, number][] = [];
    for (let at = this.roots.length - 1; at >= 0; at--)
      stack.push([this.roots[at] ?? 0, undefined, 1]);
    for (let top = stack.pop(); top !== undefined; top = stack.pop()) {
      const [at, , level] = top;
      out.push(top);
      const kids = this.nodes[at]?.kids ?? [];
      for (let kid = kids.length - 1; kid >= 0; kid--) stack.push([kids[kid] ?? 0, at, level + 1]);
    }
    return out;
  }

  siblings(parent: number | undefined): number[] | undefined {
    return parent === undefined ? this.roots : this.nodes[parent]?.kids;
  }

  detach(node: number, parent: number | undefined): void {
    const siblings = this.siblings(parent);
    const at = siblings?.indexOf(node) ?? -1;
    if (at >= 0) siblings?.splice(at, 1);
  }

  attach(node: number, parent: number | undefined, at: number): void {
    const siblings = this.siblings(parent);
    siblings?.splice(Math.min(at, siblings.length), 0, node);
  }

  /** Whether `node` stands within `of`'s subtree, `of` included. */
  within(node: number, of: number): boolean {
    const stack = [of];
    for (let at = stack.pop(); at !== undefined; at = stack.pop()) {
      if (at === node) return true;
      stack.push(...(this.nodes[at]?.kids ?? []));
    }
    return false;
  }

  written(): Written[] {
    const order = this.order();
    const place = new Map<number, number>();
    order.forEach(([at], index) => place.set(at, index));
    const out: Written[] = [];
    for (const [at, parent] of order) {
      const node = this.nodes[at];
      if (node === undefined) continue;
      out.push({
        id: node.id,
        value: node.value,
        parent: parent === undefined ? undefined : place.get(parent),
      });
    }
    return out;
  }
}

class Dev {
  readonly writer: Writer;
  readonly own: number;
  readonly counter: Counter = { next: 1 };
  head: Field;
  pending: Rec[] = [];
  offline = false;

  constructor(index: number, world: World) {
    this.writer = writer(index);
    this.own = world.writers.admit(this.writer);
    this.head = world.tree.clone();
  }

  /** The head it last received with its pending records folded over it, as the deployment folds
   * them. */
  view(): Field {
    const view = this.head.clone();
    view.fold(
      this.pending.map((rec) => [this.own, rec.ops] as const),
      undefined,
    );
    return view;
  }

  /** One whole-tree write of `edits` changes to its view: a move (to a parent outside the node's
   * subtree), a drop of a subtree, a put, or with odds `sets` one key of a node set. With `hot`,
   * half the moves and sets take one of the view's first four nodes in pre-order, and half the
   * moves their new parent among them too. */
  write(world: World, edits: number, hot: boolean, sets: number): void {
    const view = this.view();
    const standing = view.render();
    const drawn = new Drawn(standing);
    for (let edit = 0; edit < edits; edit++) {
      const order = drawn.order();
      const n = order.length;
      const pick = (): number =>
        hot && world.random.next() < 0.5
          ? world.random.below(Math.min(n, 4))
          : world.random.below(n);
      const set = world.random.next() < sets;
      const roll = world.random.next();
      if (set && n > 0) {
        const chosen = pick();
        const key = world.random.next() < 0.5 ? "a" : "b";
        const value = PALETTE[world.random.below(PALETTE.length)] ?? 0;
        const at = order[chosen]?.[0];
        const node = at === undefined ? undefined : drawn.nodes[at];
        const object = node === undefined ? undefined : Values.object(node.value);
        if (node !== undefined && object !== undefined) node.value = { ...object, [key]: value };
      } else if (roll < 0.5 && n > 0) {
        const chosen = order[pick()];
        if (chosen === undefined) continue;
        const [node, parent] = chosen;
        const targets: (number | undefined)[] = [undefined];
        for (const [at] of order) targets.push(at);
        const allowed = targets.filter(
          (target) => target === undefined || !drawn.within(target, node),
        );
        const to =
          hot && world.random.next() < 0.5
            ? allowed[world.random.below(Math.min(allowed.length, 5))]
            : allowed[world.random.below(allowed.length)];
        drawn.detach(node, parent);
        const room = drawn.siblings(to)?.length ?? 0;
        drawn.attach(node, to, world.random.below(room + 1));
      } else if (roll < 0.62 && n > 0) {
        const chosen = order[pick()];
        if (chosen !== undefined) drawn.detach(chosen[0], chosen[1]);
      } else {
        const to =
          n === 0 || world.random.next() < 0.2 ? undefined : order[world.random.below(n)]?.[0];
        const identity = world.nextIdentity++;
        drawn.nodes.push({ id: undefined, value: valued(identity), kids: [] });
        const node = drawn.nodes.length - 1;
        const room = drawn.siblings(to)?.length ?? 0;
        drawn.attach(node, to, world.random.below(room + 1));
      }
    }
    world.writes += 1;
    let ops: Op[];
    try {
      ops = Tree.diff(
        standing,
        drawn.written(),
        Author.device(this.own),
        this.counter,
        view.router,
        view.levels,
      );
    } catch (error) {
      if (!(error instanceof EmbeddedInadmissibleError)) throw error;
      world.refused += 1;
      return;
    }
    if (ops.length === 0) return;
    this.pending.push({ id: world.nextRec++, writer: this.writer, ops, sent: false });
  }

  send(world: World, max: number): void {
    let n = 0;
    let index = 0;
    while (index < this.pending.length) {
      const rec = this.pending[index];
      if (rec === undefined) break;
      if (rec.sent) {
        index += 1;
        continue;
      }
      if (n >= max) break;
      n += 1;
      if (world.random.next() < world.refuse) {
        this.pending.splice(index, 1);
        continue;
      }
      rec.sent = true;
      world.rows.push({ ...rec });
      index += 1;
    }
  }

  sync(world: World): void {
    this.head = world.tree.clone();
    this.pending = this.pending.filter((rec) => !world.folded.has(rec.id));
  }
}

interface Config {
  readonly name: string;
  readonly devices: number;
  readonly steps: number;
  readonly runs: number;
  readonly bytes: number;
  readonly refuse: number;
  readonly seed: number;
  readonly hot: boolean;
  readonly multi: number;
  readonly sets: number;
  readonly levels: number;
}

const config = (
  name: string,
  [devices, steps, runs, bytes]: readonly [number, number, number, number],
  refuse: number,
  seed: number,
  hot: boolean,
  [multi, sets]: readonly [number, number],
  levels: number,
): Config => ({ name, devices, steps, runs, bytes, refuse, seed, hot, multi, sets, levels });

const CONFIGS: readonly Config[] = [
  config("single edits: 3 devices, 200 steps", [3, 200, 3, 96], 0.0, 8, false, [0.0, 0.1], 7),
  config("refusals: 4 devices, 240 steps", [4, 240, 3, 96], 0.15, 8, false, [0.0, 0.1], 7),
  config("hot family: 6 devices, 300 steps", [6, 300, 3, 128], 0.05, 10, true, [0.0, 0.1], 7),
  config("multi-edit writes: 4 devices, 300 steps", [4, 300, 3, 96], 0.1, 10, false, [0.3, 0.1], 7),
  config("deep: 5 devices, 400 steps, 3 levels", [5, 400, 3, 96], 0.05, 8, true, [0.3, 0.05], 3),
  config(
    "bounds: 4 devices, 400 steps, runs 2 and bytes 80",
    [4, 400, 2, 80],
    0.1,
    8,
    true,
    [0.15, 0.1],
    7,
  ),
  config(
    "keys: 2 devices set the keys of one node, 300 steps",
    [2, 300, 3, 96],
    0.0,
    6,
    true,
    [0.3, 0.8],
    7,
  ),
];

const fuzz = (seed: number, o: Config): { world: World; converged: boolean; faults: Faults } => {
  const random = new Random(seed);
  const tree = Field.plant(o.seed, { bytes: o.bytes, chars: NONE, runs: o.runs }, o.levels, random);
  const world = new World(tree, random, o.refuse);
  const devices = Array.from({ length: o.devices }, (_, index) => new Dev(index + 1, world));
  for (let step = 0; step < o.steps; step++) {
    const d = devices[world.random.below(devices.length)];
    if (d === undefined) continue;
    const roll = world.random.next();
    if (roll < 0.55) {
      const edits = world.random.next() < o.multi ? 2 + world.random.below(2) : 1;
      d.write(world, edits, o.hot, o.sets);
    } else if (roll < 0.7) {
      if (!d.offline) d.send(world, 1 + world.random.below(4));
    } else if (roll < 0.82) world.fold();
    else if (roll < 0.95) {
      if (!d.offline) d.sync(world);
    } else d.offline = !d.offline;
  }
  for (const d of devices) d.offline = false;
  for (let round = 0; round < 1000; round++) {
    if (devices.every((d) => d.pending.length === 0)) break;
    for (const d of devices) d.send(world, NONE);
    world.fold();
    for (const d of devices) d.sync(world);
  }
  world.fold();
  world.tree.reread();
  const head = { value: 0x811c9dc5 };
  world.tree.digest(head);
  let converged = true;
  for (const d of devices) {
    d.sync(world);
    const mirror = { value: 0x811c9dc5 };
    d.view().digest(mirror);
    converged &&= d.pending.length === 0 && mirror.value === head.value;
  }
  const faults = world.oracle.check(world.tree);
  sum(faults, world.atFolds);
  return { world, converged, faults };
};

/** One line a config: its failures by kind, what it folded, reverted, flipped, re-keyed and
 * split, and a digest of every seed's final chunks, router and index, which the Rust port must
 * print the same. */
const search = (o: Config, seeds: number): Record<string, unknown> => {
  let [failures, threw] = [0, 0];
  let first: string | null = null;
  const counts = [0, 0, 0, 0, 0, 0, 0, 0];
  let [rekeys, splits, applied, absent] = [0, 0, 0, 0];
  let [writes, refused, flipped, cycles] = [0, 0, 0, 0];
  const ops = [0, 0, 0, 0];
  let [chunkBytes, indexBytes] = [0, 0];
  const hash = { value: 0x811c9dc5 };
  let rowsHash = 0x811c9dc5;
  for (let seed = 1; seed <= seeds; seed++) {
    let ran: ReturnType<typeof fuzz>;
    try {
      ran = fuzz(seed, o);
    } catch (error) {
      threw += 1;
      failures += 1;
      first ??= `seed ${seed}: ${errorMessage(error)}`;
      continue;
    }
    const world = ran.world;
    rekeys += world.tree.rekeys;
    splits += world.tree.splits;
    applied += world.applied;
    absent += world.oracle.absent;
    writes += world.writes;
    refused += world.refused;
    flipped += world.flipped;
    cycles += world.tree.cycles;
    world.kinds.forEach((n, at) => (ops[at] = (ops[at] ?? 0) + n));
    const word = new Uint8Array(4);
    new DataView(word.buffer).setUint32(0, world.rowsHash, true);
    rowsHash = fnv(rowsHash, word);
    const [c, i] = world.tree.digest(hash);
    chunkBytes += c;
    indexBytes += i;
    const bad = [!ran.converged, ...kinds(ran.faults)];
    if (bad.some((flag) => flag)) {
      failures += 1;
      first ??= `seed ${seed}`;
      bad.forEach((flag, at) => (counts[at] = (counts[at] ?? 0) + Number(flag)));
    }
  }
  return {
    trees: o.name,
    control: "none",
    seeds,
    failures,
    kinds: {
      converged: counts[0],
      dup: counts[1],
      lost: counts[2],
      extra: counts[3],
      misparented: counts[4],
      misplaced: counts[5],
      wrong: counts[6],
      flips: counts[7],
    },
    threw,
    first,
    writes,
    refusedOnAuthoring: refused,
    appliedRecords: applied,
    flippedRecords: flipped,
    movesReverted: cycles,
    ops: { nest: ops[0], hang: ops[1], drop: ops[2], set: ops[3] },
    opsOnRetracted: absent,
    rekeys,
    indexSplits: splits,
    finalChunkBytes: chunkBytes,
    finalIndexBytes: indexBytes,
    digest: hex(hash.value),
    rowDigest: hex(rowsHash),
  };
};

export class Trees {
  /** Prints a line a config; false when the search failed. */
  static run(this: void, seeds: number): boolean {
    let failed = 0;
    for (const o of CONFIGS) {
      const line = search(o, seeds);
      failed += Number(line.failures);
      process.stdout.write(`${JSON.stringify(line)}\n`);
    }
    return failed === 0;
  }
}
