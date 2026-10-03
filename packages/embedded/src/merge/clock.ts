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
  /** An actor beneath, which every actor beneath shares up to `at`. */
  readonly actor: Uint8Array;
  /** The one leaf beneath, when this node is a leaf. */
  readonly sole: ContextLeaf | undefined;
};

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
  return { hash, max, count, total, at, left, right, actor: left.actor, sole: undefined };
};

/**
 * The leaf nodes the tries of one clock attach, one per leaf. A leaf's hash is the hash of every
 * subtree holding it alone, so it is taken once and every trie that gains the leaf — each context
 * resolved against the clock, and the clock's own — attaches the same node. A context's leaves
 * are checked against the heights the clock placed before any is hashed, so only placed groups'
 * leaves are kept: one node per group, as the tries of the cuts the clock interns already hold.
 */
export class Paths {
  #paths = new Map<string, Node>();

  /** The subtree that holds `leaf` alone. */
  at(leaf: ContextLeaf): Node {
    const key = `${hex(leaf.actor)}:${leaf.counter}`;
    const held = this.#paths.get(key);
    if (held?.sole !== undefined && same(held.sole, leaf)) return held;
    const body = concat(Uint8Array.of(0x10), leaf.actor, u64be(leaf.counter), u64be(leaf.height));
    const node: Node = {
      hash: sha256Sync(body),
      max: leaf.height,
      count: 1,
      total: leaf.counter,
      at: DEPTH,
      left: null,
      right: null,
      actor: leaf.actor,
      sole: leaf,
    };
    this.#paths.set(key, node);
    return node;
  }

  /** A fork's own paths, so what it hashes and then drops is not kept here. */
  copy(): Paths {
    const copy = new Paths();
    copy.#paths = new Map(this.#paths);
    return copy;
  }
}

/**
 * The persistent trie.
 *
 * A clock advances one actor at a time. The actor's leaf node comes from {@link Paths}, so only the
 * branches on its path are hashed again, and every other subtree is shared with the previous trie.
 * Nodes are never mutated, which is what lets a fork of the clock share the whole structure.
 * `crates/merge/src/checkpoint.rs` `actor_clock_root` is the same hash.
 */
export class ClockTrie {
  readonly #root: Node | null;

  private constructor(root: Node | null) {
    this.#root = root;
  }

  static readonly EMPTY = new ClockTrie(null);

  static #with(node: Node | null, entry: ContextLeaf, paths: Paths): Node {
    if (node === null) return paths.at(entry);
    const equal = compareBytes(node.actor, entry.actor) === 0;
    if (node.sole !== undefined && equal) return same(node.sole, entry) ? node : paths.at(entry);
    const at = equal ? DEPTH : split(node.actor, entry.actor);
    if (at < node.at) {
      const leaf = paths.at(entry);
      return bit(entry.actor, at) === 0 ? branch(at, leaf, node) : branch(at, node, leaf);
    }
    const { left, right } = node;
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
    return new ClockTrie(ClockTrie.#build(sorted, 0, sorted.length, 0, paths));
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

  with(entry: ContextLeaf, paths = new Paths()): ClockTrie {
    return new ClockTrie(ClockTrie.#with(this.#root, entry, paths));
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
    let node = this.#root;
    while (node !== null) {
      if (node.sole !== undefined) {
        return compareBytes(node.sole.actor, actor) === 0 ? node.sole : undefined;
      }
      node = bit(actor, node.at) === 0 ? node.left : node.right;
    }
    return undefined;
  }

  /** A leaf at the greatest height: the group placed highest. */
  highest(): ContextLeaf | undefined {
    let node = this.#root;
    while (node !== null) {
      if (node.sole !== undefined) return node.sole;
      const { left, right, max }: Node = node;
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
      if (node.right !== null) stack.push(node.right);
      if (node.left !== null) stack.push(node.left);
    }
  }

  /**
   * Whether every leaf here is held by `other` through at least its counter, counting the nodes
   * compared; subtrees the two hold alike hash alike and are skipped.
   */
  within(other: ClockTrie, work?: ClosureWork): boolean {
    return ClockTrie.#within(this.#root, other.#root, work);
  }

  static #within(small: Node | null, large: Node | null, work?: ClosureWork): boolean {
    if (small === null) return true;
    if (large === null) return false;
    if (compareBytes(small.hash, large.hash) === 0) return true;
    if (work !== undefined) work.compared += 1;
    if (small.sole !== undefined) {
      const held = new ClockTrie(large).get(small.sole.actor);
      return held !== undefined && held.counter >= small.sole.counter;
    }
    if (large.sole !== undefined) return false;
    const differ =
      compareBytes(small.actor, large.actor) === 0 ? DEPTH : split(small.actor, large.actor);
    if (differ < Math.min(small.at, large.at)) return false;
    if (small.at < large.at) return false;
    if (small.at > large.at) {
      return ClockTrie.#within(
        small,
        bit(small.actor, large.at) === 0 ? large.left : large.right,
        work,
      );
    }
    return (
      ClockTrie.#within(small.left, large.left, work) &&
      ClockTrie.#within(small.right, large.right, work)
    );
  }

  /**
   * The leaves here that `base` does not hold as they are, ascending by actor; `undefined` when
   * there are more than `limit`. Subtrees the two hold alike are skipped.
   */
  changes(base: ClockTrie, limit: number): ContextLeaf[] | undefined {
    const out: ContextLeaf[] = [];
    return ClockTrie.#changes(this.#root, base.#root, limit, out) ? out : undefined;
  }

  static #changes(
    node: Node | null,
    base: Node | null,
    limit: number,
    out: ContextLeaf[],
  ): boolean {
    if (node === null) return true;
    if (base !== null && compareBytes(node.hash, base.hash) === 0) return true;
    if (node.sole !== undefined) {
      const held = base === null ? undefined : new ClockTrie(base).get(node.sole.actor);
      if (held === undefined || !same(held, node.sole)) out.push(node.sole);
      return out.length <= limit;
    }
    const descend = (into: Node | null, against: Node | null): boolean =>
      ClockTrie.#changes(into, against, limit, out);
    if (base === null || base.sole !== undefined) {
      return descend(node.left, base) && descend(node.right, base);
    }
    const differ =
      compareBytes(node.actor, base.actor) === 0 ? DEPTH : split(node.actor, base.actor);
    if (differ < Math.min(node.at, base.at)) {
      return descend(node.left, null) && descend(node.right, null);
    }
    if (node.at === base.at) {
      return descend(node.left, base.left) && descend(node.right, base.right);
    }
    if (node.at < base.at) {
      return bit(base.actor, node.at) === 0
        ? descend(node.left, base) && descend(node.right, null)
        : descend(node.left, null) && descend(node.right, base);
    }
    return descend(node, bit(node.actor, base.at) === 0 ? base.left : base.right);
  }

  /**
   * The published root: the clock bound to the one field lineage and epoch it belongs to.
   *
   * Scoping it here is what stops a context proven for one field being replayed against another.
   */
  root(lineageKey: Uint8Array, epoch: bigint): string {
    const hash = this.#root?.hash ?? EMPTY;
    const root = sha256Sync(
      concat(Uint8Array.of(3), domain.CONTEXT, lineageKey, u64be(epoch), hash, u64be(this.max)),
    );
    return `cc_${hex(root)}`;
  }
}

/** One actor a witness holds past its base: the context holds that actor through `counter`. */
export type Change = { readonly actor: Uint8Array; readonly counter: bigint };

/** At most this many changes in one witness, as `crates/merge/src/witness.rs` bounds it. */
export const MAX_CHANGES = 4096;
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

  constructor(leaves: readonly ContextLeaf[]) {
    this.#leaves = leaves;
  }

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
    this.#trie ??= ClockTrie.of(this.#leaves ?? [], paths);
    return this.#trie;
  }

  /** The published root is `cc_` plus the digest; the wire carries the digest alone. */
  root(epoch: bigint, lineage: Uint8Array, paths = new Paths()): string {
    return this.trie(paths).root(lineage, epoch).slice(3);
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
  scope: { readonly epoch: bigint; readonly lineage: Uint8Array },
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
  if (trie.root(scope.lineage, scope.epoch).slice(3) !== rootHex) return mismatch;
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
  readonly #epoch: bigint;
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
  constructor(epoch: bigint, lineage: Uint8Array) {
    this.#epoch = epoch;
    this.#lineage = lineage;
    this.#root = this.#trie.root(lineage, epoch).slice(3);
  }

  /**
   * The clock a checkpoint was folded with, restored beside its frames. The bytes are the JSON
   * `encode` stored; each placed frame's context is rebuilt from its witness in order, so every
   * cut a later witness names is held again. Only the groups whose context never resolved are
   * named in the stored clock. Not a wire shape: a checkpoint without one still imports by replay.
   */
  static decode(
    bytes: ArrayBuffer,
    lineage: Uint8Array,
    frames: readonly { readonly id: string; readonly root: string; readonly witness: Witness }[],
  ): Clock {
    const { clock, withheld } = Clock.#stored(bytes, lineage);
    const unresolved = new Set(withheld);
    const ids = new Set(frames.map(({ id }) => id));
    if (withheld.some((id) => !ids.has(id))) {
      throw new EmbeddedInvariantError(
        "clock snapshot withholds a group its checkpoint does not hold",
      );
    }
    // The frames are in delivery order, and a frame withheld then released was placed after the
    // frames it waited on: each is placed once every group its witness names is.
    const early = (witness: Witness) => witness.named.some((id) => !clock.#cuts.has(id));
    let pending = frames.filter(({ id }) => !unresolved.has(id));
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
   * A stored clock carried over the groups appended after its checkpoint, each at the height it
   * was placed at, without the checkpoint's frames. `undefined` when the stored clock withholds a
   * group: releasing it needs the frame it withholds.
   */
  static extend(
    stored: ArrayBuffer | undefined,
    lineage: Uint8Array,
    groups: readonly {
      readonly group: ClockGroup;
      readonly epoch: bigint;
      readonly height: bigint;
    }[],
  ): ArrayBuffer | undefined {
    const restored = stored === undefined ? undefined : Clock.#stored(stored, lineage);
    if (restored !== undefined && restored.withheld.length > 0) return undefined;
    const clock = restored?.clock ?? new Clock(groups[0]?.epoch ?? 0n, lineage);
    for (const { group, height } of groups) clock.#place(group, height);
    return clock.encode(groups.map(({ group }) => group.id));
  }

  static #stored(bytes: ArrayBuffer, lineage: Uint8Array): { clock: Clock; withheld: string[] } {
    const { epoch, usable, root, leaves, withheld } =
      record(JSON.parse(new TextDecoder().decode(bytes))) ?? {};
    if (
      typeof epoch !== "string" ||
      typeof usable !== "boolean" ||
      typeof root !== "string" ||
      !Array.isArray(leaves) ||
      !Array.isArray(withheld) ||
      withheld.some((id) => typeof id !== "string")
    )
      return malformed();
    const clock = new Clock(BigInt(epoch), lineage);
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
    // read; a stored clock whose leaves or epoch were altered no longer digests to it.
    if (usable && clock.#trie.root(UNSCOPED, clock.#epoch).slice(3) !== root) return malformed();
    clock.#root = clock.#trie.root(clock.#lineage, clock.#epoch).slice(3);
    clock.#usable = usable;
    return { clock, withheld };
  }

  get epoch(): bigint {
    return this.#epoch;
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
    const root = this.#trie.root(this.#lineage, this.#epoch).slice(3);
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
      { epoch: this.#epoch, lineage: this.#lineage },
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
    const copy = new Clock(this.#epoch, this.#lineage);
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
    return this.#trie.root(UNSCOPED, this.#epoch).slice(3);
  }

  /** The clock at rest, as JSON bytes stored beside a checkpoint; `groupIds` are its frames. */
  encode(groupIds: readonly string[]): ArrayBuffer {
    return new TextEncoder().encode(
      JSON.stringify({
        epoch: this.#epoch.toString(),
        usable: this.#usable,
        root: this.#unscoped(),
        leaves: [...this.#leaves.entries()].map(([actorId, leaf]) => [
          actorId,
          leaf.counter.toString(),
          leaf.height.toString(),
        ]),
        withheld: groupIds.filter((id) => !this.#heights.has(id)),
      }),
    ).buffer;
  }
}
