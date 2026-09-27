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
import { u64be } from "./bytes.js";
import { ACTOR_BYTES, compareBytes, concat, hex, IdentityError, unhex } from "./identity.js";
import { sha256Sync } from "./hash.js";
import { refuse } from "./refusal.js";
import { record } from "../lib/record";
import { EmbeddedInvariantError } from "../lib/error";

const DEPTH = ACTOR_BYTES * 8;
/** The one lineage every context root is digested over; hosted admission scopes fields. */
export const LINEAGE = new Uint8Array(32);
/** `actor 16 || throughCounter 8 || terminalHeight 8`. */
const CONTEXT_LEAF_BYTES = 32;
/** One leaf per actor the author had applied, bounded as the checkpoint clock is. */
const MAX_CONTEXT_LEAVES = 4096;

/** One actor's leaf of the clock a group was authored against. */
export type ContextLeaf = {
  readonly actor: Uint8Array;
  readonly counter: bigint;
  readonly height: bigint;
};

/** What a claimed context resolves to: where it places the group and what the group stands on. */
export type ResolvedContext = {
  readonly height: bigint;
  readonly dependencies: readonly string[];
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
  readonly left: Node | null;
  readonly right: Node | null;
  /** The one leaf beneath, when there is exactly one. */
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

/**
 * One hash per depth, and only 129 of them, because an empty subtree's contents are known: it has
 * none. Depth is hashed in so an empty subtree at one level cannot be substituted for another.
 */
const EMPTY: readonly Uint8Array[] = Array.from({ length: DEPTH + 1 }, (_, depth) =>
  sha256Sync(Uint8Array.of(2, depth)),
);

const empty = (depth: number): Uint8Array => {
  const hash = EMPTY[depth];
  if (hash === undefined) throw new IdentityError("invalidLength");
  return hash;
};

const branch = (depth: number, left: Node | null, right: Node | null): Node => {
  const leftMax = left?.max ?? 0n;
  const rightMax = right?.max ?? 0n;
  const max = leftMax > rightMax ? leftMax : rightMax;
  const hash = sha256Sync(
    concat(
      Uint8Array.of(1, depth),
      left?.hash ?? empty(depth + 1),
      right?.hash ?? empty(depth + 1),
      u64be(max),
    ),
  );
  const sole = left === null ? right?.sole : right === null ? left.sole : undefined;
  return { hash, max, left, right, sole };
};

/**
 * The single-leaf paths the tries of one clock attach, one per leaf.
 *
 * A subtree holding one leaf hashes the same wherever it hangs, since only the leaf and the depth
 * go into it. So a leaf's path is hashed once, up to the shallowest depth any trie has hung it at,
 * and every trie that gains the leaf — each context resolved against the clock, and the clock's
 * own — attaches the node at its depth. A context's leaves are checked against the heights the
 * clock placed before any is hashed, so only placed groups' leaves are kept: one path per group,
 * as the tries of the cuts the clock interns already hold.
 */
export class Paths {
  #paths = new Map<string, { readonly node: Node; readonly depth: number }>();

  /** The subtree at `depth` that holds `leaf` alone. */
  at(leaf: ContextLeaf, depth: number): Node {
    const key = `${hex(leaf.actor)}:${leaf.counter}`;
    const held = this.#paths.get(key);
    const reused = held?.node.sole !== undefined && same(held.node.sole, leaf) ? held : undefined;
    let node = reused?.node ?? Paths.#leaf(leaf);
    let at = reused?.depth ?? DEPTH;
    if (at <= depth) {
      for (; at < depth; at += 1) {
        const next: Node | null = bit(leaf.actor, at) === 0 ? node.left : node.right;
        if (next === null) throw new IdentityError("invalidLength");
        node = next;
      }
      return node;
    }
    while (at > depth) {
      at -= 1;
      node = bit(leaf.actor, at) === 0 ? branch(at, node, null) : branch(at, null, node);
    }
    this.#paths.set(key, { node, depth });
    return node;
  }

  /** A fork's own paths, so what it hashes and then drops is not kept here. */
  copy(): Paths {
    const copy = new Paths();
    copy.#paths = new Map(this.#paths);
    return copy;
  }

  static #leaf(leaf: ContextLeaf): Node {
    const body = concat(Uint8Array.of(0), leaf.actor, u64be(leaf.counter), u64be(leaf.height));
    return { hash: sha256Sync(body), max: leaf.height, left: null, right: null, sole: leaf };
  }
}

/**
 * The persistent trie.
 *
 * A clock advances one actor at a time. The actor's new path comes from {@link Paths}, so only the
 * branches above the depth it hangs at — where other actors share its prefix — are hashed again,
 * and every other subtree is shared with the previous trie. Nodes are never mutated, which is what
 * lets a fork of the clock share the whole structure.
 */
export class ClockTrie {
  readonly #root: Node | null;

  private constructor(root: Node | null) {
    this.#root = root;
  }

  static readonly EMPTY = new ClockTrie(null);

  static #with(node: Node | null, entry: ContextLeaf, depth: number, paths: Paths): Node {
    if (node === null) return paths.at(entry, depth);
    if (node.sole !== undefined) {
      if (same(node.sole, entry)) return node;
      if (compareBytes(node.sole.actor, entry.actor) === 0) return paths.at(entry, depth);
    }
    return bit(entry.actor, depth) === 0
      ? branch(depth, ClockTrie.#with(node.left, entry, depth + 1, paths), node.right)
      : branch(depth, node.left, ClockTrie.#with(node.right, entry, depth + 1, paths));
  }

  /** The trie over a whole context at once; one actor, one leaf, or membership is ambiguous. */
  static of(entries: readonly ContextLeaf[], paths = new Paths()): ClockTrie {
    const sorted = [...entries].sort((left, right) => compareBytes(left.actor, right.actor));
    let trie = ClockTrie.EMPTY;
    let previous: ContextLeaf | undefined;
    for (const entry of sorted) {
      if (previous !== undefined && compareBytes(previous.actor, entry.actor) === 0) {
        throw new IdentityError("nonCanonicalText");
      }
      previous = entry;
      trie = trie.with(entry, paths);
    }
    return trie;
  }

  with(entry: ContextLeaf, paths = new Paths()): ClockTrie {
    return new ClockTrie(ClockTrie.#with(this.#root, entry, 0, paths));
  }

  /** The greatest height any leaf beneath the root proves. */
  get max(): bigint {
    return this.#root?.max ?? 0n;
  }

  /**
   * The published root: the clock bound to the one field lineage and epoch it belongs to.
   *
   * Scoping it here is what stops a context proven for one field being replayed against another.
   */
  root(lineageKey: Uint8Array, epoch: bigint): string {
    const hash = this.#root?.hash ?? empty(0);
    const root = sha256Sync(
      concat(Uint8Array.of(3), domain.CONTEXT, lineageKey, u64be(epoch), hash, u64be(this.max)),
    );
    return `cc_${hex(root)}`;
  }
}

/**
 * The context one group claims: the leaves its author had applied, sorted by actor.
 *
 * The wire commits to the root the leaves digest to rather than to a dependency array, so a
 * group's causal placement is proven — only a set the reader has actually held can produce the
 * root — rather than trusted.
 */
export class Context {
  readonly leaves: readonly ContextLeaf[];
  /** The trie over `leaves`, once a root has been derived from it. */
  #trie: ClockTrie | undefined;

  constructor(leaves: readonly ContextLeaf[]) {
    this.leaves = leaves;
  }

  /** The leaves that follow a group's operations on the wire, ascending by actor. */
  static decode(bytes: Uint8Array): Context {
    if (bytes.length % CONTEXT_LEAF_BYTES !== 0) refuse("trailingBytes");
    const count = bytes.length / CONTEXT_LEAF_BYTES;
    if (count > MAX_CONTEXT_LEAVES) refuse("nonCanonical");
    const leaves: ContextLeaf[] = [];
    for (let index = 0; index < count; index += 1) {
      const at = index * CONTEXT_LEAF_BYTES;
      const actor = bytes.slice(at, at + 16);
      if (actor.every((byte) => byte === 0)) refuse("zeroActor");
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
    if (this.leaves.length > MAX_CONTEXT_LEAVES) refuse("limitExceeded");
    return concat(
      ...this.leaves.map((leaf) => concat(leaf.actor, u64be(leaf.counter), u64be(leaf.height))),
    );
  }

  /** The groups the leaves name, spelled as the engine keys groups. */
  get groupIds(): string[] {
    return this.leaves.map((leaf) => `${hex(leaf.actor)}:${leaf.counter}`);
  }

  /**
   * The published root is `cc_` plus the digest; the wire carries the digest alone.
   *
   * With `base` — a cut the closure law puts below this one — the trie is `base`'s with only the
   * leaves it lacks or holds older, so a context one leaf past its heaviest head's cut hashes that
   * leaf's path alone. `crates/merge/src/engine/clock_tree.rs` derives the same way. With `paths`,
   * a leaf whose path the clock already hashed is attached rather than hashed again.
   */
  root(epoch: bigint, base?: Context, paths = new Paths()): string {
    return this.#tree(base, paths).root(LINEAGE, epoch).slice(3);
  }

  #tree(base: Context | undefined, paths: Paths): ClockTrie {
    if (this.#trie !== undefined) return this.#trie;
    if (base === undefined) {
      this.#trie = ClockTrie.of(this.leaves, paths);
      return this.#trie;
    }
    const held = new Map(base.leaves.map((leaf) => [hex(leaf.actor), leaf]));
    let trie = base.#tree(undefined, paths);
    for (const leaf of this.leaves) {
      const below = held.get(hex(leaf.actor));
      if (below?.counter !== leaf.counter || below.height !== leaf.height) {
        trie = trie.with(leaf, paths);
      }
    }
    this.#trie = trie;
    return trie;
  }

  /** Whether this context is downward closed over `cutOf`: see {@link Closure}. */
  closed(cutOf: (groupId: string) => Context | undefined): boolean {
    return new Closure(this).advance(cutOf) === true;
  }

  /**
   * Resolve against the heights `heightOf` knows: every leaf names a distinct actor's group at the
   * height it was placed, the context is closed over `cutOf` when the caller can read cuts, and the
   * leaves digest to `rootHex`. `undefined` when the claim does not hold; the caller decides
   * whether a leaf it cannot find is early or wrong.
   */
  resolve(
    epoch: bigint,
    rootHex: string,
    heightOf: (groupId: string) => bigint | undefined,
    cutOf?: (groupId: string) => Context | undefined,
    paths?: Paths,
  ): ResolvedContext | undefined {
    let maximum = 0n;
    const dependencies: string[] = [];
    const seen = new Set<string>();
    for (const leaf of this.leaves) {
      const actor = hex(leaf.actor);
      const id = `${actor}:${leaf.counter}`;
      if (seen.has(actor) || heightOf(id) !== leaf.height) return undefined;
      seen.add(actor);
      dependencies.push(id);
      if (leaf.height > maximum) maximum = leaf.height;
    }
    if (cutOf !== undefined && !this.closed(cutOf)) return undefined;
    const heaviest = this.leaves.reduce<ContextLeaf | undefined>(
      (top, leaf) => (top === undefined || leaf.height > top.height ? leaf : top),
      undefined,
    );
    const base =
      cutOf === undefined || heaviest === undefined
        ? undefined
        : cutOf(`${hex(heaviest.actor)}:${heaviest.counter}`);
    if (this.root(epoch, base, paths) !== rootHex) return undefined;
    return { height: maximum + 1n, dependencies };
  }
}

/** What one closure check spent: distinct head cuts joined and the cut leaves visited. */
export interface ClosureWork {
  readonly heads: number;
  readonly leaves: number;
}

/**
 * The downward-closure law for one context: every leaf's own context is below it, so the cut it
 * names holds everything each group in it stood on. With the actor-chain law this is transitive,
 * which is what lets one counter per actor stand for the author's whole causal past.
 *
 * Leaves are joined heaviest first, and a leaf a joined cut already covers is skipped: that cut is
 * closed and below this one. A cut is one object per root wherever cuts are interned, so heads
 * authored on one clock are joined once, and the work is the sum of the distinct head cuts.
 *
 * A check is resumable: `advance` stops at the first head whose cut `cutOf` cannot give and names
 * it, so a history that reads cuts asynchronously fetches exactly the heads and resumes.
 * `crates/merge/src/engine/context.rs` is the same law.
 */
export class Closure {
  readonly #bound: ReadonlyMap<string, bigint>;
  readonly #heads: readonly ContextLeaf[];
  readonly #covered = new Map<string, bigint>();
  readonly #joined = new Set<Context>();
  #at = 0;
  #joins = 0;
  #leaves = 0;

  constructor(context: Context) {
    this.#bound = new Map(context.leaves.map((leaf) => [hex(leaf.actor), leaf.counter]));
    this.#heads = [...context.leaves].sort((left, right) =>
      left.height === right.height ? 0 : left.height > right.height ? -1 : 1,
    );
  }

  get work(): ClosureWork {
    return { heads: this.#joins, leaves: this.#leaves };
  }

  /** Whether the context is closed, or the group whose cut the check needs next. */
  advance(cutOf: (groupId: string) => Context | undefined): boolean | { readonly needs: string } {
    for (; this.#at < this.#heads.length; this.#at += 1) {
      const head = this.#heads[this.#at];
      if (head === undefined) break;
      const actor = hex(head.actor);
      if ((this.#covered.get(actor) ?? -1n) >= head.counter) continue;
      const id = `${actor}:${head.counter}`;
      const cut = cutOf(id);
      if (cut === undefined) return { needs: id };
      this.#covered.set(actor, head.counter);
      if (this.#joined.has(cut)) continue;
      this.#joined.add(cut);
      this.#joins += 1;
      for (const leaf of cut.leaves) {
        this.#leaves += 1;
        const below = hex(leaf.actor);
        if ((this.#bound.get(below) ?? -1n) < leaf.counter) return false;
        if ((this.#covered.get(below) ?? -1n) < leaf.counter)
          this.#covered.set(below, leaf.counter);
      }
    }
    return true;
  }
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
 * A context is resolved from the leaves the group carries, not from whether this clock passed
 * through the same root in its own delivery order — two replicas applying concurrent groups never
 * do. Each leaf must name a group this clock has applied at the height the leaf claims, and the
 * leaves must digest to the root; the digest is cached by root so a run of groups standing on the
 * same context hashes it once.
 */
export class Clock {
  readonly #epoch: bigint;
  #leaves = new Map<string, ContextLeaf>();
  #heights = new Map<string, bigint>();
  /** The context each placed group was authored against: what closure joins. */
  #cuts = new Map<string, Context>();
  /** One context per root, so groups authored on one clock share the cut closure joins once. */
  #interned = new Map<string, Context>();
  #trie = ClockTrie.EMPTY;
  #paths = new Paths();
  /** Leaves applied since the trie last produced a root, folded in when a root is next read. */
  #pending: ContextLeaf[] = [];
  #resolved = new Map<string, ResolvedContext>();
  #root: string | undefined;
  #usable = true;

  constructor(epoch: bigint) {
    this.#epoch = epoch;
    const root = this.#trie.root(LINEAGE, epoch).slice(3);
    this.#root = root;
    this.#resolved.set(root, { height: 1n, dependencies: [] });
  }

  /**
   * The clock a checkpoint was folded with, restored beside its frames instead of replayed. The
   * bytes are the JSON `encode` stored. A placed group's height is one past the greatest height
   * its own context leaves claim, which is what `apply` recorded when the fold resolved it, so the
   * heights are recomputed from the frames; only the groups whose context never resolved are
   * named. That keeps the stored clock the size of its actors, not of its history. Not a wire
   * shape: a checkpoint without one still imports by replay.
   */
  static decode(
    bytes: ArrayBuffer,
    frames: readonly { readonly id: string; readonly root: string; readonly context: Context }[],
  ): Clock {
    const { clock, withheld } = Clock.#stored(bytes);
    const unresolved = new Set(withheld);
    const ids = new Set(frames.map(({ id }) => id));
    if (withheld.some((id) => !ids.has(id))) {
      throw new EmbeddedInvariantError(
        "clock snapshot withholds a group its checkpoint does not hold",
      );
    }
    for (const { id, root: authored, context } of frames) {
      if (unresolved.has(id)) continue;
      clock.#cut(id, authored, context);
      clock.#heights.set(id, Clock.#height(context));
    }
    return clock;
  }

  /**
   * A stored clock carried over the groups appended after its checkpoint, without the
   * checkpoint's frames. Each appended group was placed when it was appended, so it is applied at
   * one past the greatest height its context claims rather than resolved again against heights
   * the checkpoint alone knows. `undefined` when the stored clock withholds a group: releasing it
   * needs the frame it withholds.
   */
  static extend(
    stored: ArrayBuffer | undefined,
    groups: readonly {
      readonly group: ClockGroup;
      readonly epoch: bigint;
      readonly root: string;
      readonly context: Context;
    }[],
  ): ArrayBuffer | undefined {
    const restored = stored === undefined ? undefined : Clock.#stored(stored);
    if (restored !== undefined && restored.withheld.length > 0) return undefined;
    const clock = restored?.clock ?? new Clock(groups[0]?.epoch ?? 0n);
    for (const { group, root, context } of groups) {
      if (clock.#usable)
        clock.apply(group, { height: Clock.#height(context), dependencies: [] }, root, context);
    }
    return clock.encode(groups.map(({ group }) => group.id));
  }

  static #height(context: Context): bigint {
    return context.leaves.reduce((top, leaf) => (leaf.height > top ? leaf.height : top), 0n) + 1n;
  }

  static #stored(bytes: ArrayBuffer): { clock: Clock; withheld: string[] } {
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
    const clock = new Clock(BigInt(epoch));
    for (const entry of leaves) {
      const [actorId, counter, height] = Array.isArray(entry) ? entry : [];
      if (typeof actorId !== "string" || typeof counter !== "string" || typeof height !== "string")
        return malformed();
      const actor = actorBytes(actorId);
      if (actor === null) throw new EmbeddedInvariantError("clock snapshot names an invalid actor");
      const leaf = { actor, counter: BigInt(counter), height: BigInt(height) };
      clock.#leaves.set(actorId, leaf);
      clock.#trie = clock.#trie.with(leaf, clock.#paths);
    }
    // The root is derived from the leaves, so a stored clock whose leaves or epoch were altered
    // no longer digests to the root it names.
    if (usable && clock.#trie.root(LINEAGE, clock.#epoch).slice(3) !== root) return malformed();
    clock.#root = root;
    clock.#usable = usable;
    return { clock, withheld };
  }

  get epoch(): bigint {
    return this.#epoch;
  }

  /** The root of this whole clock, hashed over the leaves applied since it was last read. */
  get root(): string {
    if (this.#root !== undefined) return this.#root;
    for (const leaf of this.#pending) this.#trie = this.#trie.with(leaf, this.#paths);
    this.#pending = [];
    const root = this.#trie.root(LINEAGE, this.#epoch).slice(3);
    this.#root = root;
    if (!this.#resolved.has(root)) {
      this.#resolved.set(root, {
        height: this.#trie.max + 1n,
        dependencies: [...this.#leaves.entries()].map(
          ([actorId, leaf]) => `${actorId}:${leaf.counter}`,
        ),
      });
    }
    return root;
  }

  /** Whether `claimed` names exactly the leaves of this whole clock. */
  #whole(claimed: Context): boolean {
    return (
      claimed.leaves.length === this.#leaves.size &&
      claimed.leaves.every((leaf) => {
        const held = this.#leaves.get(hex(leaf.actor));
        return held?.counter === leaf.counter && held.height === leaf.height;
      })
    );
  }

  /** The paths this clock's tries attach, for a context resolved against it elsewhere. */
  get paths(): Paths {
    return this.#paths;
  }

  get usable(): boolean {
    return this.#usable;
  }

  /** The context this clock stands on, for the next group authored here. */
  get context(): Context {
    return new Context(
      [...this.#leaves.entries()]
        .sort(([left], [right]) => (left < right ? -1 : left > right ? 1 : 0))
        .map(([, leaf]) => leaf),
    );
  }

  /** The height one group was placed at, or `undefined` for one whose context never resolved. */
  height(groupId: string): bigint | undefined {
    return this.#heights.get(groupId);
  }

  /** The context a placed group was authored against, one object per root. */
  cut(groupId: string): Context | undefined {
    return this.#cuts.get(groupId);
  }

  #cut(groupId: string, rootHex: string, claimed: Context): void {
    let cut = this.#interned.get(rootHex);
    if (cut === undefined) {
      cut = claimed;
      this.#interned.set(rootHex, cut);
    }
    this.#cuts.set(groupId, cut);
  }

  /** Resolve the context a group claims: its leaves, all applied at the heights they name. */
  resolve(rootHex: string, claimed: Context): ResolvedContext | undefined {
    if (!this.#usable) return undefined;
    if (!this.#resolved.has(rootHex) && this.#whole(claimed) && this.root !== rootHex) {
      return undefined;
    }
    const cached = this.#resolved.get(rootHex);
    if (cached !== undefined) return cached;
    const context = claimed.resolve(
      this.#epoch,
      rootHex,
      (id) => this.#heights.get(id),
      (id) => this.#cuts.get(id),
      this.#paths,
    );
    if (context !== undefined) this.#resolved.set(rootHex, context);
    return context;
  }

  /**
   * Whether a claimed context names work this clock has not applied. Such a context is not wrong,
   * only early: the group it names may still arrive, so the claim is deferred rather than refused.
   */
  missing(claimed: Context): boolean {
    return claimed.groupIds.some((id) => !this.#heights.has(id));
  }

  /**
   * Place one group that resolved to `context` from `claimed`, digesting to `rootHex`; the clock
   * then stands on it too.
   */
  apply(group: ClockGroup, context: ResolvedContext, rootHex: string, claimed: Context): void {
    if (!this.#usable) return;
    const actor = actorBytes(group.actorId);
    if (actor === null || !/^[0-9]+$/.test(group.counter)) {
      this.#usable = false;
      return;
    }
    const counter = BigInt(group.counter);
    this.#heights.set(group.id, context.height);
    this.#cut(group.id, rootHex, claimed);
    const held = this.#leaves.get(group.actorId);
    if (held === undefined || counter >= held.counter) {
      const leaf = { actor, counter, height: context.height };
      this.#leaves.set(group.actorId, leaf);
      this.#pending.push(leaf);
      this.#root = undefined;
    }
  }

  /** Resolve and, when it resolves, apply in one step. */
  advance(group: ClockGroup, rootHex: string, claimed: Context): ResolvedContext | undefined {
    const context = this.resolve(rootHex, claimed);
    if (context !== undefined) this.apply(group, context, rootHex, claimed);
    return context;
  }

  copy(): Clock {
    const copy = new Clock(this.#epoch);
    copy.#leaves = new Map(this.#leaves);
    copy.#heights = new Map(this.#heights);
    copy.#cuts = new Map(this.#cuts);
    copy.#interned = new Map(this.#interned);
    copy.#trie = this.#trie;
    copy.#paths = this.#paths.copy();
    copy.#pending = [...this.#pending];
    copy.#resolved = new Map(this.#resolved);
    copy.#root = this.#root;
    copy.#usable = this.#usable;
    return copy;
  }

  /** The clock at rest, as JSON bytes stored beside a checkpoint; `groupIds` are its frames. */
  encode(groupIds: readonly string[]): ArrayBuffer {
    return new TextEncoder().encode(
      JSON.stringify({
        epoch: this.#epoch.toString(),
        usable: this.#usable,
        root: this.root,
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
