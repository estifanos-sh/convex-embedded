/**
 * The causal-context clock: what one author had seen when it wrote, matching
 * `crates/merge/src/engine/context.rs`. Field lineage is checked by hosted admission, not here.
 *
 * A context is a set of `(actor, counter, height)` leaves in a 128-level binary trie keyed by the
 * actor's bits. It is sparse because almost every subtree is empty and every empty subtree at a
 * given depth hashes the same, so a context naming two actors costs two paths rather than 2^128
 * nodes. Each branch also carries the greatest height beneath it, which is what lets an admitted
 * group derive its own causal height from the root alone — one past the maximum the context
 * proves — without walking the leaves.
 */

import * as domain from "./domain.js";
import { ByteReader, u64be, vu32, vu64 } from "./bytes.js";
import { ACTOR_BYTES, compareBytes, concat, hex, IdentityError, unhex } from "./identity.js";
import { sha256Sync } from "./hash.js";
import { refuse } from "./refusal.js";
import { record } from "../lib/record";
import { EmbeddedInvariantError } from "../lib/error";

const DEPTH = ACTOR_BYTES * 8;
/** The lineage a stored clock's check root is digested for: none. */
const UNSCOPED = new Uint8Array(32);
/** A stored cut's leaf: `actor 16 || throughCounter 8 || terminalHeight 8`. */
const CONTEXT_LEAF_BYTES = 32;

/** One actor's leaf of the clock a group was authored against. */
export type ContextLeaf = {
  readonly actor: Uint8Array;
  readonly counter: bigint;
  readonly height: bigint;
};

/** One group as the clock reads it: who wrote it, its counter, and the context it claims. */
export type ClockGroup = {
  readonly id: string;
  readonly actorId: string;
  readonly counter: string;
};

type Node = {
  readonly hash: Uint8Array;
  readonly max: bigint;
  /** How many leaves are beneath, and the sum of their counters. */
  readonly count: number;
  readonly total: bigint;
  /** The actor bit this node branches at; a leaf's is past the last bit. */
  readonly at: number;
  readonly left: Node | null;
  readonly right: Node | null;
  /**
   * Whether `left` and `right` are held. A branch read back from storage is its summary until the
   * store loads its body; a leaf has no children to hold.
   */
  readonly body: boolean;
  /** An actor beneath, which every actor beneath shares up to `at`. */
  readonly actor: Uint8Array;
  /** The one leaf beneath, when this node is a leaf. */
  readonly sole: ContextLeaf | undefined;
};

/** Branches whose bodies the store does not hold: what a reader loads before asking again. */
export class MissingNode extends Error {
  readonly keys: readonly string[];

  constructor(keys: readonly string[]) {
    super(`clock nodes ${keys.join(", ")} are not loaded`);
    this.keys = keys;
  }
}

const bit = (actor: Uint8Array, depth: number): number => {
  const byte = actor[depth >> 3];
  if (byte === undefined) throw new IdentityError("invalidLength");
  return (byte >> (7 - (depth & 7))) & 1;
};

const same = (left: ContextLeaf, right: ContextLeaf): boolean =>
  left.counter === right.counter &&
  left.height === right.height &&
  compareBytes(left.actor, right.actor) === 0;

/** The first actor bit two distinct actors differ at. */
const split = (left: Uint8Array, right: Uint8Array): number => {
  for (let depth = 0; depth < DEPTH; depth += 1) {
    if (bit(left, depth) !== bit(right, depth)) return depth;
  }
  throw new IdentityError("nonCanonicalText");
};

/** The root of a clock with no leaves. */
const EMPTY = sha256Sync(Uint8Array.of(0x12));

/**
 * A branch exists only at a bit where both sides hold leaves: the trie is path-compressed, and a
 * leaf's full actor bytes bind the prefix a compressed path skips. `actor` is any actor beneath,
 * which is what a later leaf is compared with to find where it splits from this subtree.
 */
const branch = (at: number, left: Node, right: Node): Node => {
  const max = left.max > right.max ? left.max : right.max;
  const hash = sha256Sync(concat(Uint8Array.of(0x11, at), left.hash, right.hash, u64be(max)));
  const count = left.count + right.count;
  const total = left.total + right.total;
  return {
    hash,
    max,
    count,
    total,
    at,
    left,
    right,
    body: true,
    actor: left.actor,
    sole: undefined,
  };
};

const leafNode = (leaf: ContextLeaf): Node => ({
  hash: sha256Sync(
    concat(Uint8Array.of(0x10), leaf.actor, u64be(leaf.counter), u64be(leaf.height)),
  ),
  max: leaf.height,
  count: 1,
  total: leaf.counter,
  at: DEPTH,
  left: null,
  right: null,
  body: true,
  actor: leaf.actor,
  sole: leaf,
});

/** A minimal LEB128 of a non-negative integer of any width. */
const varint = (value: bigint): Uint8Array => {
  const bytes: number[] = [];
  let rest = value;
  do {
    const byte = Number(rest & 0x7fn);
    rest >>= 7n;
    bytes.push(rest === 0n ? byte : byte | 0x80);
  } while (rest !== 0n);
  return Uint8Array.from(bytes);
};

const readVarint = (reader: ByteReader): bigint => {
  let value = 0n;
  for (let shift = 0n; ; shift += 7n) {
    const byte = reader.byte();
    value |= BigInt(byte & 0x7f) << shift;
    if ((byte & 0x80) === 0) return value;
  }
};

/** A node as its parent's stored body names it: a leaf whole, a branch by its summary. */
const encodeSummary = (node: Node): Uint8Array =>
  node.sole !== undefined
    ? concat(
        Uint8Array.of(0x00),
        node.sole.actor,
        varint(node.sole.counter),
        varint(node.sole.height),
      )
    : concat(
        Uint8Array.of(0x01, node.at),
        node.hash,
        node.actor,
        varint(node.max),
        varint(BigInt(node.count)),
        varint(node.total),
      );

const decodeSummary = (reader: ByteReader): Node => {
  if (reader.byte() === 0x00) {
    const actor = reader.take(ACTOR_BYTES);
    return leafNode({ actor, counter: readVarint(reader), height: readVarint(reader) });
  }
  const at = reader.byte();
  const hash = reader.take(32);
  const actor = reader.take(ACTOR_BYTES);
  const max = readVarint(reader);
  const count = Number(readVarint(reader));
  const total = readVarint(reader);
  return {
    hash,
    max,
    count,
    total,
    at,
    left: null,
    right: null,
    body: false,
    actor,
    sole: undefined,
  };
};

/**
 * Actor bits one stored page spans: a page holds a branch and the branches beneath it that split on
 * bits of the same span, at most `2 ** PAGE_BITS - 1` of them, so a walk loads a page where it
 * would load a branch.
 */
const PAGE_BITS = 4;

/** The span of actor bits a branch splits in, which decides the page that holds it. */
const span = (node: Node): number => Math.floor(node.at / PAGE_BITS);

/**
 * The nodes the tries of one clock share. A leaf's hash is the hash of every subtree holding it
 * alone, so it is taken once and every trie that gains the leaf attaches the same node. A branch
 * read back from storage arrives as its summary and is opened here once its body is loaded; a
 * node's key is its hash, so a stored body is checked against the key it is filed under.
 */
export class Paths {
  #paths = new Map<string, Node>();
  #bodies = new Map<string, Node>();

  /** The subtree that holds `leaf` alone. */
  at(leaf: ContextLeaf): Node {
    const key = `${hex(leaf.actor)}:${leaf.counter}`;
    const held = this.#paths.get(key);
    if (held?.sole !== undefined && same(held.sole, leaf)) return held;
    const node = leafNode(leaf);
    this.#paths.set(key, node);
    return node;
  }

  /** `node` with its children held: itself, or the body this store loaded for it. */
  open(node: Node): Node {
    if (node.body) return node;
    const key = hex(node.hash);
    const body = this.#bodies.get(key);
    if (body === undefined) throw new MissingNode([key]);
    return body;
  }

  /** Whether the body of the branch filed under `key` is held. */
  has(key: string): boolean {
    return this.#bodies.has(key);
  }

  /**
   * The stored page `root` heads: its body and the bodies of the branches beneath it that split in
   * its span of actor bits, each length-prefixed, `root`'s first. A branch beneath in a later span
   * heads a page of its own.
   */
  page(root: Node): Uint8Array {
    const parts: Uint8Array[] = [];
    const stack = [root];
    for (let node = stack.pop(); node !== undefined; node = stack.pop()) {
      const open = this.open(node);
      const body = Paths.encode(open);
      parts.push(vu32(body.length), body);
      for (const child of [open.left, open.right])
        if (child !== null && child.sole === undefined && span(child) === span(root))
          stack.push(child);
    }
    return concat(vu32(parts.length / 2), ...parts);
  }

  /**
   * Hold every branch body of the page filed under `key`, each checked against its own hash; the
   * first is the branch the page is filed under.
   */
  loadPage(key: string, bytes: Uint8Array): void {
    const reader = new ByteReader(bytes);
    const count = reader.vu32();
    for (let index = 0; index < count; index += 1) {
      const body = new ByteReader(reader.take(reader.vu32()));
      const at = body.byte();
      const left = decodeSummary(body);
      const right = decodeSummary(body);
      const node = branch(at, left, right);
      const held = hex(node.hash);
      if (index === 0 && held !== key)
        throw new EmbeddedInvariantError(`stored clock page ${key} does not digest to its key`);
      this.#bodies.set(held, node);
    }
  }

  /** A branch's stored body: its bit and both children's summaries. */
  static encode(node: Node): Uint8Array {
    if (node.left === null || node.right === null) {
      throw new EmbeddedInvariantError("only a branch with its children has a stored body");
    }
    return concat(Uint8Array.of(node.at), encodeSummary(node.left), encodeSummary(node.right));
  }

  /** A fork's own paths, so what it hashes and then drops is not kept here. */
  copy(): Paths {
    const copy = new Paths();
    copy.#paths = new Map(this.#paths);
    copy.#bodies = new Map(this.#bodies);
    return copy;
  }
}

/**
 * The persistent trie.
 *
 * A clock advances one actor at a time. The actor's leaf node comes from {@link Paths}, so only the
 * branches on its path are hashed again, and every other subtree is shared with the previous trie.
 * Nodes are never mutated, which is what lets a fork of the clock share the whole structure. A trie
 * read back from storage opens its branches through its {@link Paths} as it walks them.
 * `crates/merge/src/checkpoint.rs` `actor_clock_root` is the same hash.
 */
export class ClockTrie {
  readonly #root: Node | null;
  readonly #paths: Paths;

  private constructor(root: Node | null, paths: Paths) {
    this.#root = root;
    this.#paths = paths;
  }

  static readonly EMPTY = new ClockTrie(null, new Paths());

  /** The trie a stored summary names, opened through `paths` as it is walked. */
  static stored(summary: Uint8Array, paths: Paths): ClockTrie {
    if (summary.length === 0) return new ClockTrie(null, paths);
    return new ClockTrie(decodeSummary(new ByteReader(summary)), paths);
  }

  /** The summary a store files this trie under; empty for the empty trie. */
  get summary(): Uint8Array {
    return this.#root === null ? new Uint8Array(0) : encodeSummary(this.#root);
  }

  /** The key of this trie's root body, when its root is a branch. */
  get key(): string | undefined {
    return this.#root === null || this.#root.sole !== undefined ? undefined : hex(this.#root.hash);
  }

  /**
   * Every page of this trie that `stored` does not name, each with the key it is filed under: the
   * root's page and the page of every branch beneath that splits in a later span than its parent.
   * A store files them so the trie reads back a page at a time; a subtree read back from storage is
   * stored whole.
   */
  *fresh(stored: (key: string) => boolean): Generator<readonly [string, Uint8Array]> {
    // The root's page, then the page of every branch beneath that heads one; a stored page holds
    // its whole subtree's pages already.
    const stack = this.#root === null || this.#root.sole !== undefined ? [] : [this.#root];
    for (let top = stack.pop(); top !== undefined; top = stack.pop()) {
      const key = hex(top.hash);
      // A branch known only by its summary was read from a stored page, so its own is stored.
      if (stored(key) || !top.body) continue;
      yield [key, this.#paths.page(top)];
      const within = [top];
      for (let node = within.pop(); node !== undefined; node = within.pop()) {
        const open = this.#open(node);
        for (const child of [open.left, open.right]) {
          if (child === null || child.sole !== undefined) continue;
          if (span(child) === span(top)) within.push(child);
          else stack.push(child);
        }
      }
    }
  }

  #open(node: Node): Node {
    return this.#paths.open(node);
  }

  static #with(node: Node | null, entry: ContextLeaf, paths: Paths): Node {
    if (node === null) return paths.at(entry);
    const equal = compareBytes(node.actor, entry.actor) === 0;
    if (node.sole !== undefined && equal) return same(node.sole, entry) ? node : paths.at(entry);
    const at = equal ? DEPTH : split(node.actor, entry.actor);
    if (at < node.at) {
      const leaf = paths.at(entry);
      return bit(entry.actor, at) === 0 ? branch(at, leaf, node) : branch(at, node, leaf);
    }
    const { left, right } = paths.open(node);
    if (left === null || right === null) throw new IdentityError("invalidLength");
    return bit(entry.actor, node.at) === 0
      ? branch(node.at, ClockTrie.#with(left, entry, paths), right)
      : branch(node.at, left, ClockTrie.#with(right, entry, paths));
  }

  /**
   * The trie over a whole context at once, each node hashed once; one actor, one leaf, or
   * membership is ambiguous.
   */
  static of(entries: readonly ContextLeaf[], paths = new Paths()): ClockTrie {
    const sorted = [...entries].sort((left, right) => compareBytes(left.actor, right.actor));
    for (let at = 1; at < sorted.length; at += 1) {
      const [previous, entry] = [sorted[at - 1], sorted[at]];
      if (previous && entry && compareBytes(previous.actor, entry.actor) === 0) {
        throw new IdentityError("nonCanonicalText");
      }
    }
    return new ClockTrie(ClockTrie.#build(sorted, 0, sorted.length, 0, paths), paths);
  }

  /** `sorted[from..to]`, every actor sharing its first `depth` bits. */
  static #build(
    sorted: readonly ContextLeaf[],
    from: number,
    to: number,
    depth: number,
    paths: Paths,
  ): Node | null {
    const first = sorted[from];
    if (first === undefined || from >= to) return null;
    if (to - from === 1) return paths.at(first);
    let at = depth;
    let split = from;
    for (; at < DEPTH; at += 1) {
      split = from;
      while (split < to && bit(sorted[split]?.actor ?? first.actor, at) === 0) split += 1;
      if (split > from && split < to) break;
    }
    const left = ClockTrie.#build(sorted, from, split, at + 1, paths);
    const right = ClockTrie.#build(sorted, split, to, at + 1, paths);
    if (left === null || right === null) throw new IdentityError("nonCanonicalText");
    return branch(at, left, right);
  }

  with(entry: ContextLeaf, paths = this.#paths): ClockTrie {
    return new ClockTrie(ClockTrie.#with(this.#root, entry, paths), paths);
  }

  /** The greatest height any leaf beneath the root proves. */
  get max(): bigint {
    return this.#root?.max ?? 0n;
  }

  /** How many leaves the trie holds. */
  get size(): number {
    return this.#root?.count ?? 0;
  }

  /**
   * The sum of every leaf's counter: for two tries one holds pointwise below the other, equal
   * sizes and totals are equal tries, read without walking either.
   */
  get total(): bigint {
    return this.#root?.total ?? 0n;
  }

  /** The leaf `actor` holds here. */
  get(actor: Uint8Array): ContextLeaf | undefined {
    return ClockTrie.#get(this.#root, actor, this.#paths);
  }

  static #get(from: Node | null, actor: Uint8Array, paths: Paths): ContextLeaf | undefined {
    let node = from;
    while (node !== null) {
      if (node.sole !== undefined) {
        return compareBytes(node.sole.actor, actor) === 0 ? node.sole : undefined;
      }
      const open = paths.open(node);
      node = bit(actor, open.at) === 0 ? open.left : open.right;
    }
    return undefined;
  }

  /** A leaf at the greatest height: the group placed highest. */
  highest(): ContextLeaf | undefined {
    let node = this.#root;
    while (node !== null) {
      if (node.sole !== undefined) return node.sole;
      const { left, right, max }: Node = this.#open(node);
      node = left !== null && left.max === max ? left : right;
    }
    return undefined;
  }

  /** Every leaf, ascending by actor. */
  *leaves(): Generator<ContextLeaf> {
    const stack: Node[] = this.#root === null ? [] : [this.#root];
    for (let node = stack.pop(); node !== undefined; node = stack.pop()) {
      if (node.sole !== undefined) {
        yield node.sole;
        continue;
      }
      const open = this.#open(node);
      if (open.right !== null) stack.push(open.right);
      if (open.left !== null) stack.push(open.left);
    }
  }

  /**
   * Whether every leaf here is held by `other` through at least its counter, counting the nodes
   * compared; subtrees the two hold alike hash alike and are skipped.
   */
  within(other: ClockTrie, work?: ClosureWork): boolean {
    return ClockTrie.#within(this.#root, other.#root, this.#paths, other.#paths, work);
  }

  static #within(
    small: Node | null,
    large: Node | null,
    mine: Paths,
    theirs: Paths,
    work?: ClosureWork,
  ): boolean {
    if (small === null) return true;
    if (large === null) return false;
    if (compareBytes(small.hash, large.hash) === 0) return true;
    if (work !== undefined) work.compared += 1;
    if (small.sole !== undefined) {
      const held = ClockTrie.#get(large, small.sole.actor, theirs);
      return held !== undefined && held.counter >= small.sole.counter;
    }
    if (large.sole !== undefined) return false;
    const differ =
      compareBytes(small.actor, large.actor) === 0 ? DEPTH : split(small.actor, large.actor);
    if (differ < Math.min(small.at, large.at)) return false;
    if (small.at < large.at) return false;
    const open = theirs.open(large);
    if (small.at > large.at) {
      return ClockTrie.#within(
        small,
        bit(small.actor, large.at) === 0 ? open.left : open.right,
        mine,
        theirs,
        work,
      );
    }
    const own = mine.open(small);
    return (
      ClockTrie.#within(own.left, open.left, mine, theirs, work) &&
      ClockTrie.#within(own.right, open.right, mine, theirs, work)
    );
  }

  /**
   * The leaves here that `base` does not hold as they are, ascending by actor; `undefined` when
   * there are more than `limit`. Subtrees the two hold alike are skipped.
   */
  changes(base: ClockTrie, limit: number): ContextLeaf[] | undefined {
    const out: ContextLeaf[] = [];
    const walk = (node: Node | null, against: Node | null): boolean => {
      if (node === null) return true;
      if (against !== null && compareBytes(node.hash, against.hash) === 0) return true;
      if (node.sole !== undefined) {
        const held =
          against === null ? undefined : ClockTrie.#get(against, node.sole.actor, base.#paths);
        if (held === undefined || !same(held, node.sole)) out.push(node.sole);
        return out.length <= limit;
      }
      const open = this.#open(node);
      if (against === null || against.sole !== undefined) {
        return walk(open.left, against) && walk(open.right, against);
      }
      const differ =
        compareBytes(node.actor, against.actor) === 0 ? DEPTH : split(node.actor, against.actor);
      if (differ < Math.min(node.at, against.at)) {
        return walk(open.left, null) && walk(open.right, null);
      }
      const theirs = base.#paths.open(against);
      if (node.at === against.at) {
        return walk(open.left, theirs.left) && walk(open.right, theirs.right);
      }
      if (node.at < against.at) {
        return bit(against.actor, node.at) === 0
          ? walk(open.left, against) && walk(open.right, null)
          : walk(open.left, null) && walk(open.right, against);
      }
      return walk(node, bit(node.actor, against.at) === 0 ? theirs.left : theirs.right);
    };
    return walk(this.#root, base.#root) ? out : undefined;
  }

  /**
   * The keys of the branches walks to each of `actors` would open next and the store does not
   * hold: a reader loads them and asks again, a level at a time.
   */
  /**
   * The keys of the branches a walk of the whole trie opens next that the store does not hold:
   * what loading every branch, a level at a time, reads.
   */
  unloadedWhole(): string[] {
    const keys = new Set<string>();
    const pending: (Node | null)[] = [this.#root];
    for (let node = pending.pop(); node !== undefined; node = pending.pop()) {
      if (node === null || node.sole !== undefined) continue;
      if (!node.body && !this.#paths.has(hex(node.hash))) {
        keys.add(hex(node.hash));
        continue;
      }
      const open = this.#open(node);
      pending.push(open.left, open.right);
    }
    return [...keys];
  }

  /** Every branch body this trie holds, each with its key: the whole trie as a store files it. */
  *bodies(): Generator<readonly [string, Uint8Array]> {
    const stack = this.#root === null ? [] : [this.#root];
    for (let node = stack.pop(); node !== undefined; node = stack.pop()) {
      if (node.sole !== undefined) continue;
      const open = this.#open(node);
      yield [hex(node.hash), Paths.encode(open)];
      if (open.left !== null) stack.push(open.left);
      if (open.right !== null) stack.push(open.right);
    }
  }

  unloaded(actors: readonly Uint8Array[]): string[] {
    const keys = new Set<string>();
    for (const actor of actors) {
      let node = this.#root;
      while (node !== null && node.sole === undefined) {
        if (!node.body && !this.#paths.has(hex(node.hash))) {
          keys.add(hex(node.hash));
          break;
        }
        const open = this.#open(node);
        node = bit(actor, open.at) === 0 ? open.left : open.right;
      }
    }
    return [...keys];
  }

  /**
   * The keys of the branches comparing this trie with `other` would open next — where their hashes
   * differ — and either store does not hold.
   */
  unloadedAgainst(other: ClockTrie): string[] {
    const keys = new Set<string>();
    const pending: [Node | null, Node | null][] = [[this.#root, other.#root]];
    const opened = (node: Node, paths: Paths): Node | undefined => {
      if (node.body || paths.has(hex(node.hash))) return paths.open(node);
      keys.add(hex(node.hash));
      return undefined;
    };
    for (let pair = pending.pop(); pair !== undefined; pair = pending.pop()) {
      const [mine, theirs] = pair;
      if (mine === null || theirs === null || compareBytes(mine.hash, theirs.hash) === 0) continue;
      if (mine.sole !== undefined) {
        for (const key of new ClockTrie(theirs, other.#paths).unloaded([mine.sole.actor])) {
          keys.add(key);
        }
        continue;
      }
      if (theirs.sole !== undefined) continue;
      const own = opened(mine, this.#paths);
      const their = opened(theirs, other.#paths);
      if (own === undefined || their === undefined) continue;
      if (own.at === their.at) {
        pending.push([own.left, their.left], [own.right, their.right]);
      } else if (own.at > their.at) {
        pending.push([own, bit(own.actor, their.at) === 0 ? their.left : their.right]);
      } else {
        pending.push([bit(their.actor, own.at) === 0 ? own.left : own.right, their]);
      }
    }
    return [...keys];
  }
  /**
   * The branches {@link changes} against `base` opens that are not loaded, on either side: a walk
   * after loading what a round of this names, and again, opens nothing unloaded.
   */
  unloadedChanges(other: ClockTrie): string[] {
    // The pairs `changes` walks, in the same order of cases, so every branch it opens is named
    // here and a walk after loading these opens nothing unloaded.
    const keys = new Set<string>();
    const pending: [Node | null, Node | null][] = [[this.#root, other.#root]];
    const opened = (node: Node, paths: Paths): Node | undefined => {
      if (node.body || paths.has(hex(node.hash))) return paths.open(node);
      keys.add(hex(node.hash));
      return undefined;
    };
    for (let pair = pending.pop(); pair !== undefined; pair = pending.pop()) {
      const [mine, theirs] = pair;
      if (mine === null) continue;
      if (theirs !== null && compareBytes(mine.hash, theirs.hash) === 0) continue;
      if (mine.sole !== undefined) {
        if (theirs === null) continue;
        for (const key of new ClockTrie(theirs, other.#paths).unloaded([mine.sole.actor])) {
          keys.add(key);
        }
        continue;
      }
      const own = opened(mine, this.#paths);
      if (own === undefined) continue;
      if (theirs === null || theirs.sole !== undefined) {
        pending.push([own.left, theirs], [own.right, theirs]);
        continue;
      }
      const differ =
        compareBytes(own.actor, theirs.actor) === 0 ? DEPTH : split(own.actor, theirs.actor);
      if (differ < Math.min(own.at, theirs.at)) {
        pending.push([own.left, null], [own.right, null]);
        continue;
      }
      const their = opened(theirs, other.#paths);
      if (their === undefined) continue;
      if (own.at === their.at) {
        pending.push([own.left, their.left], [own.right, their.right]);
      } else if (own.at < their.at) {
        pending.push(
          bit(their.actor, own.at) === 0 ? [own.left, theirs] : [own.left, null],
          bit(their.actor, own.at) === 0 ? [own.right, null] : [own.right, theirs],
        );
      } else {
        pending.push([own, bit(own.actor, their.at) === 0 ? their.left : their.right]);
      }
    }
    return [...keys];
  }

  /**
   * The published root: the clock bound to the one field lineage it belongs to.
   *
   * Scoping it here is what stops a context proven for one field being replayed against another.
   */
  root(lineageKey: Uint8Array): string {
    const hash = this.#root?.hash ?? EMPTY;
    const root = sha256Sync(
      concat(Uint8Array.of(3), domain.CONTEXT, lineageKey, hash, u64be(this.max)),
    );
    return `cc_${hex(root)}`;
  }
}

/** One actor a witness holds past its base: the context holds that actor through `counter`. */
export type Change = { readonly actor: Uint8Array; readonly counter: bigint };

/**
 * At most this many changes in one witness, as `crates/merge/src/witness.rs` bounds it: admitting
 * one reads a group row per change and files about a branch per change, inside one Convex
 * transaction's 4,096 index ranges.
 */
export const MAX_CHANGES = 1024;
const GROUP_BYTES = 24;

const groupText = (actor: Uint8Array, counter: bigint): string => `${hex(actor)}:${counter}`;

/**
 * How a receiver rebuilds the context a frame's root commits to: a base it already holds — nothing,
 * or a group of the context's own past, with that group's context — and the actors held past it.
 * Never part of the group's identity: the root is, and any hop may describe the same context
 * against another base. `crates/merge/src/witness.rs` is the same grammar:
 * `kind 0x00` (empty) or `0x01 || groupId 24`, then `n` and `n × (actor 16 || counter)`, actors
 * strictly ascending, counts and counters minimal LEB128.
 */
export class Witness {
  readonly base: Uint8Array | null;
  readonly changes: readonly Change[];

  constructor(base: Uint8Array | null, changes: readonly Change[]) {
    this.base = base;
    this.changes = changes;
  }

  static readonly EMPTY = new Witness(null, []);

  /** `leaves` as a self-contained witness: the empty base and every leaf a change. */
  static full(leaves: readonly ContextLeaf[]): Witness {
    return new Witness(
      null,
      [...leaves]
        .sort((left, right) => compareBytes(left.actor, right.actor))
        .map(({ actor, counter }) => ({ actor, counter })),
    );
  }

  /** The witness `bytes` are, which run to their end. */
  static decode(bytes: Uint8Array): Witness {
    const reader = new ByteReader(bytes);
    const kind = reader.byte();
    let base: Uint8Array | null = null;
    if (kind === 0x01) {
      base = reader.take(GROUP_BYTES);
      if (base.subarray(0, ACTOR_BYTES).every((byte) => byte === 0)) refuse("zeroActor");
    } else if (kind !== 0x00) {
      refuse("unknownTag");
    }
    const count = reader.vu32();
    if (count > MAX_CHANGES) refuse("limitExceeded");
    const changes: Change[] = [];
    for (let index = 0; index < count; index += 1) {
      const actor = reader.take(ACTOR_BYTES);
      if (actor.every((byte) => byte === 0)) refuse("zeroActor");
      const previous = changes.at(-1);
      if (previous !== undefined && compareBytes(previous.actor, actor) >= 0) {
        refuse("nonCanonical");
      }
      changes.push({ actor, counter: reader.vu64() });
    }
    if (reader.rest.length > 0) refuse("trailingBytes");
    return new Witness(base, changes);
  }

  encode(): Uint8Array {
    if (this.changes.length > MAX_CHANGES) refuse("limitExceeded");
    return concat(
      this.base === null ? Uint8Array.of(0x00) : concat(Uint8Array.of(0x01), this.base),
      vu32(this.changes.length),
      ...this.changes.map(({ actor, counter }) => concat(actor, vu64(counter))),
    );
  }

  /** The base group, spelled as the engine keys groups. */
  get baseId(): string | undefined {
    if (this.base === null) return undefined;
    const counter = new DataView(this.base.buffer, this.base.byteOffset + ACTOR_BYTES, 8);
    return groupText(this.base.subarray(0, ACTOR_BYTES), counter.getBigUint64(0, false));
  }

  /** Every group the witness names, its base first: what its group waits on. */
  get named(): string[] {
    const base = this.baseId;
    const changes = this.changes.map(({ actor, counter }) => groupText(actor, counter));
    return base === undefined ? changes : [base, ...changes];
  }
}

/**
 * A set of context leaves: a context resolved from a witness, or one a caller states whole. Its
 * trie is built once, on first use.
 */
export class Context {
  #leaves: readonly ContextLeaf[] | undefined;
  #trie: ClockTrie | undefined;
  #unread = false;

  constructor(leaves: readonly ContextLeaf[]) {
    this.#leaves = leaves;
  }

  /** The context of a group nothing asks what its author saw: never read, so never loaded. */
  static readonly unread: Context = (() => {
    const context = new Context([]);
    context.#unread = true;
    return context;
  })();

  static of(trie: ClockTrie): Context {
    const context = new Context([]);
    context.#leaves = undefined;
    context.#trie = trie;
    return context;
  }

  /** The leaves a stored cut holds, as `actor 16 || counter 8 || height 8` each, ascending. */
  static decode(bytes: Uint8Array): Context {
    if (bytes.length % CONTEXT_LEAF_BYTES !== 0) refuse("trailingBytes");
    const leaves: ContextLeaf[] = [];
    for (let at = 0; at < bytes.length; at += CONTEXT_LEAF_BYTES) {
      const actor = bytes.slice(at, at + ACTOR_BYTES);
      const previous = leaves.at(-1);
      if (previous !== undefined && compareBytes(previous.actor, actor) >= 0) {
        refuse("nonCanonical");
      }
      const view = new DataView(bytes.buffer, bytes.byteOffset + at, CONTEXT_LEAF_BYTES);
      leaves.push({
        actor,
        counter: view.getBigUint64(16, false),
        height: view.getBigUint64(24, false),
      });
    }
    return new Context(leaves);
  }

  encode(): Uint8Array {
    return concat(
      ...this.leaves.map((leaf) => concat(leaf.actor, u64be(leaf.counter), u64be(leaf.height))),
    );
  }

  get leaves(): readonly ContextLeaf[] {
    this.#leaves ??= [...this.trie().leaves()];
    return this.#leaves;
  }

  trie(paths = new Paths()): ClockTrie {
    if (this.#unread) throw new EmbeddedInvariantError("a context nothing was to read was read");
    this.#trie ??= ClockTrie.of(this.#leaves ?? [], paths);
    return this.#trie;
  }

  /** The published root is `cc_` plus the digest; the wire carries the digest alone. */
  root(lineage: Uint8Array, paths = new Paths()): string {
    return this.trie(paths).root(lineage).slice(3);
  }
}

/** What a witness resolves to: where it places the group and what the group stands on. */
export type ResolvedContext = {
  readonly height: bigint;
  /** The groups the witness names; their pasts together are the group's. */
  readonly dependencies: readonly string[];
  readonly context: Context;
};

export type Resolution = ResolvedContext | { readonly refused: "contextMismatch" | "nonCanonical" };

/** Closure work: distinct head cuts checked, and trie nodes those checks compared. */
export interface ClosureWork {
  heads: number;
  compared: number;
}

/**
 * Rebuild the context `witness` describes and resolve it: every group it names placed (the
 * caller has checked), each change past its base, the result downward closed, and digesting to
 * `rootHex`. The base is closed by construction — a resolved cut with its own group added — so
 * only each change's own cut is checked, by comparing tries and skipping what they share.
 * `crates/merge/src/engine/context.rs` is the same law. A group's height is one past the greatest
 * height of the groups the witness names: the base's own height is above everything in its cut.
 */
export function resolveWitness(
  witness: Witness,
  scope: { readonly lineage: Uint8Array },
  rootHex: string,
  heightOf: (groupId: string) => bigint | undefined,
  cutOf: (groupId: string) => Context | undefined,
  paths: Paths,
  work?: ClosureWork,
): Resolution {
  const mismatch = { refused: "contextMismatch" } as const;
  let base = ClockTrie.EMPTY;
  let height = 0n;
  const baseId = witness.baseId;
  if (baseId !== undefined && witness.base !== null) {
    const cut = cutOf(baseId);
    const placed = heightOf(baseId);
    if (cut === undefined || placed === undefined) return mismatch;
    const counter = new DataView(witness.base.buffer, witness.base.byteOffset + ACTOR_BYTES, 8);
    base = cut.trie(paths).with(
      {
        actor: witness.base.subarray(0, ACTOR_BYTES),
        counter: counter.getBigUint64(0, false),
        height: placed,
      },
      paths,
    );
    height = placed;
  }
  let trie = base;
  const heads: { id: string; height: bigint }[] = [];
  for (const { actor, counter } of witness.changes) {
    if ((base.get(actor)?.counter ?? -1n) >= counter) return { refused: "nonCanonical" };
    const id = groupText(actor, counter);
    const placed = heightOf(id);
    if (placed === undefined) return mismatch;
    trie = trie.with({ actor, counter, height: placed }, paths);
    heads.push({ id, height: placed });
    if (placed > height) height = placed;
  }
  heads.sort((left, right) =>
    left.height === right.height ? 0 : left.height > right.height ? -1 : 1,
  );
  const joined = new Set<Context>();
  for (const head of heads) {
    const cut = cutOf(head.id);
    if (cut === undefined) return mismatch;
    if (joined.has(cut)) continue;
    joined.add(cut);
    if (work !== undefined) work.heads += 1;
    if (!cut.trie(paths).within(trie, work)) return mismatch;
  }
  if (trie.root(scope.lineage).slice(3) !== rootHex) return mismatch;
  return { height: height + 1n, dependencies: witness.named, context: Context.of(trie) };
}

const malformed = (): never => {
  throw new EmbeddedInvariantError("merge checkpoint clock is malformed.");
};

const actorBytes = (actor: string): Uint8Array | null =>
  actor.length !== ACTOR_BYTES * 2 || !/^[0-9a-f]+$/.test(actor) ? null : unhex(actor);

/**
 * This field's causal clock, advanced in delivery order.
 *
 * A group's causal height is one past the greatest its own context proves, never a value it
 * supplied; a first group stands on the empty clock and sits at height one.
 *
 * A context is resolved from the witness the group carries, not from whether this clock passed
 * through the same root in its own delivery order — two replicas applying concurrent groups never
 * do. Each named group must be one this clock placed, and the rebuilt context must digest to the
 * root.
 */
export class Clock {
  readonly #lineage: Uint8Array;
  #leaves = new Map<string, ContextLeaf>();
  #heights = new Map<string, bigint>();
  /** The context each placed group was authored against: what a witness naming it rebuilds from. */
  #cuts = new Map<string, Context>();
  /** One context per root, so groups authored on one clock share one cut. */
  #interned = new Map<string, Context>();
  #trie = ClockTrie.EMPTY;
  #paths = new Paths();
  /** Leaves applied since the trie last produced a root, folded in when a root is next read. */
  #pending: ContextLeaf[] = [];
  #root: string | undefined;
  #usable = true;
  readonly work: ClosureWork = { heads: 0, compared: 0 };

  /** Every root this clock digests is bound to `lineage`, the field it is the clock of. */
  constructor(lineage: Uint8Array) {
    this.#lineage = lineage;
    this.#root = this.#trie.root(lineage).slice(3);
  }

  /**
   * The clock a checkpoint was folded with, restored beside its frames. The bytes are the JSON
   * `encode` stored; each placed frame's context is rebuilt from its witness in order, so every
   * cut a later witness names is held again. Nothing the component stores withholds a group: a
   * push standing on work not placed is deferred, and a restore refuses a snapshot any of whose
   * groups would not place. Not a wire shape: a checkpoint without one still imports by replay.
   */
  static decode(
    bytes: ArrayBuffer,
    lineage: Uint8Array,
    frames: readonly { readonly id: string; readonly root: string; readonly witness: Witness }[],
  ): Clock {
    const clock = Clock.#stored(bytes, lineage);
    // The frames are in delivery order, and a frame withheld then released was placed after the
    // frames it waited on: each is placed once every group its witness names is.
    const early = (witness: Witness) => witness.named.some((id) => !clock.#cuts.has(id));
    let pending = [...frames];
    while (pending.length > 0) {
      const waiting = pending.filter(({ witness }) => early(witness));
      if (waiting.length === pending.length) return malformed();
      for (const { id, root, witness } of pending) {
        if (early(witness)) continue;
        const resolved = clock.#resolve(root, witness);
        if (resolved === undefined || "refused" in resolved) return malformed();
        clock.#heights.set(id, resolved.height);
        clock.#cut(id, root, resolved.context);
      }
      pending = waiting;
    }
    return clock;
  }

  /**
   * A field's clock paged as the component stores it: its trie, opened through `paths` as far as a
   * walk loads it. It answers its root and its context; nothing authors on it.
   */
  static paged(trie: ClockTrie, paths: Paths, lineage: Uint8Array): Clock {
    const clock = new Clock(lineage);
    clock.#trie = trie;
    clock.#paths = paths;
    clock.#root = trie.root(lineage).slice(3);
    return clock;
  }

  /**
   * A stored clock carried over the groups appended after its checkpoint, each at the height it
   * was placed at, without the checkpoint's frames.
   */
  static extend(
    stored: ArrayBuffer | undefined,
    lineage: Uint8Array,
    groups: readonly {
      readonly group: ClockGroup;
      readonly height: bigint;
    }[],
  ): ArrayBuffer {
    const clock = stored === undefined ? new Clock(lineage) : Clock.#stored(stored, lineage);
    for (const { group, height } of groups) clock.#place(group, height);
    return clock.encode();
  }

  static #stored(bytes: ArrayBuffer, lineage: Uint8Array): Clock {
    const { usable, root, leaves } = record(JSON.parse(new TextDecoder().decode(bytes))) ?? {};
    if (typeof usable !== "boolean" || typeof root !== "string" || !Array.isArray(leaves))
      return malformed();
    const clock = new Clock(lineage);
    const held: ContextLeaf[] = [];
    for (const entry of leaves) {
      const [actorId, counter, height] = Array.isArray(entry) ? entry : [];
      if (typeof actorId !== "string" || typeof counter !== "string" || typeof height !== "string")
        return malformed();
      const actor = actorBytes(actorId);
      if (actor === null) throw new EmbeddedInvariantError("clock snapshot names an invalid actor");
      const leaf = { actor, counter: BigInt(counter), height: BigInt(height) };
      clock.#leaves.set(actorId, leaf);
      clock.#heights.set(groupText(actor, leaf.counter), leaf.height);
      held.push(leaf);
    }
    clock.#trie = ClockTrie.of(held, clock.#paths);
    // The stored root is digested for no field, so one stored clock checks wherever its field is
    // read; a stored clock whose leaves were altered no longer digests to it.
    if (usable && clock.#trie.root(UNSCOPED).slice(3) !== root) return malformed();
    clock.#root = clock.#trie.root(clock.#lineage).slice(3);
    clock.#usable = usable;
    return clock;
  }

  /** Fold the leaves applied since the trie was last read into it. */
  #settle(): void {
    for (const leaf of this.#pending) this.#trie = this.#trie.with(leaf, this.#paths);
    this.#pending = [];
  }

  /** The root of this whole clock, hashed over the leaves applied since it was last read. */
  get root(): string {
    if (this.#root !== undefined) return this.#root;
    this.#settle();
    const root = this.#trie.root(this.#lineage).slice(3);
    this.#root = root;
    return root;
  }

  /** The leaves a context resolved against this clock attach. */
  get paths(): Paths {
    return this.#paths;
  }

  get usable(): boolean {
    return this.#usable;
  }

  /** The context this clock stands on, for the next group authored here. */
  get context(): Context {
    this.#settle();
    return Context.of(this.#trie);
  }

  /**
   * The witness a group `actorId` authors on this whole clock carries: against whichever base
   * leaves the fewest changes — the author's own previous group, the group placed highest, or
   * nothing — counted by walking only what the candidate's trie does not share with the clock.
   */
  witness(actorId: string): Witness {
    this.#settle();
    const current = this.#trie;
    let best: Witness | undefined;
    let limit = current.size;
    const own = this.#leaves.get(actorId);
    for (const leaf of [own, current.highest()]) {
      if (leaf === undefined) continue;
      const id = groupText(leaf.actor, leaf.counter);
      const cut = this.#cuts.get(id);
      if (cut === undefined) continue;
      const base = cut.trie(this.#paths).with(leaf, this.#paths);
      const changes = current.changes(base, limit);
      if (changes === undefined || (best !== undefined && changes.length >= limit)) continue;
      limit = changes.length;
      best = new Witness(
        concat(leaf.actor, u64be(leaf.counter)),
        changes.map(({ actor, counter }) => ({ actor, counter })),
      );
    }
    return best ?? Witness.full([...current.leaves()]);
  }

  /** The height one group was placed at, or `undefined` for one whose context never resolved. */
  height(groupId: string): bigint | undefined {
    return this.#heights.get(groupId);
  }

  /** The context a placed group was authored against, one object per root. */
  cut(groupId: string): Context | undefined {
    return this.#cuts.get(groupId);
  }

  #cut(groupId: string, rootHex: string, context: Context): void {
    let cut = this.#interned.get(rootHex);
    if (cut === undefined) {
      cut = context;
      this.#interned.set(rootHex, cut);
    }
    this.#cuts.set(groupId, cut);
  }

  #resolve(rootHex: string, witness: Witness): Resolution | undefined {
    if (!this.#usable || this.missing(witness)) return undefined;
    return resolveWitness(
      witness,
      { lineage: this.#lineage },
      rootHex,
      (id) => this.#heights.get(id),
      (id) => this.#cuts.get(id),
      this.#paths,
      this.work,
    );
  }

  /**
   * Resolve the context a group claims from its witness; `undefined` while it names a group this
   * clock has not placed.
   */
  resolve(rootHex: string, witness: Witness): Resolution | undefined {
    return this.#resolve(rootHex, witness);
  }

  /**
   * Whether a witness names work this clock has not applied. Such a context is not wrong, only
   * early: the group it names may still arrive, so the claim is deferred rather than refused.
   */
  missing(witness: Witness): boolean {
    return witness.named.some((id) => !this.#heights.has(id));
  }

  #place(group: ClockGroup, height: bigint): void {
    if (!this.#usable) return;
    const actor = actorBytes(group.actorId);
    if (actor === null || !/^[0-9]+$/.test(group.counter)) {
      this.#usable = false;
      return;
    }
    const counter = BigInt(group.counter);
    this.#heights.set(group.id, height);
    const held = this.#leaves.get(group.actorId);
    if (held === undefined || counter >= held.counter) {
      const leaf = { actor, counter, height };
      this.#leaves.set(group.actorId, leaf);
      this.#pending.push(leaf);
      this.#root = undefined;
    }
  }

  /** Place one group whose witness resolved to `context`, digesting to `rootHex`. */
  apply(group: ClockGroup, context: ResolvedContext, rootHex: string): void {
    if (!this.#usable) return;
    this.#cut(group.id, rootHex, context.context);
    this.#place(group, context.height);
  }

  /** Resolve and, when it resolves, apply in one step. */
  advance(group: ClockGroup, rootHex: string, witness: Witness): Resolution | undefined {
    const resolved = this.#resolve(rootHex, witness);
    if (resolved !== undefined && !("refused" in resolved)) this.apply(group, resolved, rootHex);
    return resolved;
  }

  copy(): Clock {
    // Folded here rather than in the copy, so the leaves applied since are hashed once whichever
    // copy reads a root, not again by every fork.
    this.#settle();
    const copy = new Clock(this.#lineage);
    copy.#leaves = new Map(this.#leaves);
    copy.#heights = new Map(this.#heights);
    copy.#cuts = new Map(this.#cuts);
    copy.#interned = new Map(this.#interned);
    copy.#trie = this.#trie;
    copy.#paths = this.#paths.copy();
    copy.#pending = [...this.#pending];
    copy.#root = this.#root;
    copy.#usable = this.#usable;
    return copy;
  }

  /** This clock's root digested for no field, after folding in the leaves applied since. */
  #unscoped(): string {
    this.#settle();
    return this.#trie.root(UNSCOPED).slice(3);
  }

  /** The clock at rest, as JSON bytes stored beside a checkpoint. */
  encode(): ArrayBuffer {
    return new TextEncoder().encode(
      JSON.stringify({
        usable: this.#usable,
        root: this.#unscoped(),
        leaves: [...this.#leaves.entries()].map(([actorId, leaf]) => [
          actorId,
          leaf.counter.toString(),
          leaf.height.toString(),
        ]),
      }),
    ).buffer;
  }
}
