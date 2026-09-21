/**
 * The sparse causal-context clock: what one author had seen when it wrote.
 *
 * A context is a set of `(actor, counter, height)` leaves in a 128-level binary trie keyed by the
 * actor's bits. It is sparse because almost every subtree is empty and every empty subtree at a
 * given depth hashes the same, so a context naming two actors costs two paths rather than 2^128
 * nodes.
 *
 * Each branch also carries the greatest height beneath it. That is what lets an admitted group
 * derive its own causal height from the root alone — one past the maximum the context proves —
 * without walking the leaves.
 */

import * as domain from "./domain.js";
import { u64be } from "./bytes.js";
import { ACTOR_BYTES, compareBytes, concat, hex, IdentityError } from "./identity.js";
import { sha256Sync } from "./hash.js";

const DEPTH = ACTOR_BYTES * 8;

export type ClockEntry = {
  readonly actor: Uint8Array;
  readonly counter: bigint;
  readonly height: bigint;
};

type Node = {
  readonly hash: Uint8Array;
  readonly max: bigint;
  readonly left: Node | null;
  readonly right: Node | null;
};

const bit = (actor: Uint8Array, depth: number): number => {
  const byte = actor[depth >> 3];
  if (byte === undefined) throw new IdentityError("invalidLength");
  return (byte >> (7 - (depth & 7))) & 1;
};

/**
 * The persistent trie.
 *
 * A clock advances one actor at a time, so only that actor's path — 128 nodes — is rehashed and
 * every other subtree is shared with the previous trie. Nodes are never mutated, which is what
 * lets a fork of the clock share the whole structure.
 */
export class ClockTrie {
  readonly #root: Node | null;

  private constructor(root: Node | null) {
    this.#root = root;
  }

  static readonly EMPTY = new ClockTrie(null);

  /**
   * One hash per depth, and only 129 of them, because an empty subtree's contents are known: it
   * has none. Depth is hashed in so an empty subtree at one level cannot be substituted for another.
   */
  static readonly #empty = new Map<number, Uint8Array>();

  static #emptyHash(depth: number): Uint8Array {
    let hash = ClockTrie.#empty.get(depth);
    if (hash === undefined) {
      hash = sha256Sync(Uint8Array.of(2, depth));
      ClockTrie.#empty.set(depth, hash);
    }
    return hash;
  }

  static #branch(depth: number, left: Node | null, right: Node | null): Node {
    const leftHash = left?.hash ?? ClockTrie.#emptyHash(depth + 1);
    const rightHash = right?.hash ?? ClockTrie.#emptyHash(depth + 1);
    const leftMax = left?.max ?? 0n;
    const rightMax = right?.max ?? 0n;
    const max = leftMax > rightMax ? leftMax : rightMax;
    return {
      hash: sha256Sync(concat(Uint8Array.of(1, depth), leftHash, rightHash, u64be(max))),
      max,
      left,
      right,
    };
  }

  static #leaf(entry: ClockEntry): Node {
    const body = concat(Uint8Array.of(0), entry.actor, u64be(entry.counter), u64be(entry.height));
    return { hash: sha256Sync(body), max: entry.height, left: null, right: null };
  }

  static #with(node: Node | null, entry: ClockEntry, depth: number): Node {
    if (depth === DEPTH) return ClockTrie.#leaf(entry);
    if (bit(entry.actor, depth) === 0) {
      return ClockTrie.#branch(
        depth,
        ClockTrie.#with(node?.left ?? null, entry, depth + 1),
        node?.right ?? null,
      );
    }
    return ClockTrie.#branch(
      depth,
      node?.left ?? null,
      ClockTrie.#with(node?.right ?? null, entry, depth + 1),
    );
  }

  /** The trie over a whole context at once; one actor, one leaf, or membership is ambiguous. */
  static of(entries: readonly ClockEntry[]): ClockTrie {
    const sorted = [...entries].sort((left, right) => compareBytes(left.actor, right.actor));
    let trie = ClockTrie.EMPTY;
    let previous: ClockEntry | undefined;
    for (const entry of sorted) {
      if (previous !== undefined && compareBytes(previous.actor, entry.actor) === 0) {
        throw new IdentityError("nonCanonicalText");
      }
      previous = entry;
      trie = trie.with(entry);
    }
    return trie;
  }

  with(entry: ClockEntry): ClockTrie {
    return new ClockTrie(ClockTrie.#with(this.#root, entry, 0));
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
    const hash = this.#root?.hash ?? ClockTrie.#emptyHash(0);
    const root = sha256Sync(
      concat(Uint8Array.of(3), domain.CONTEXT, lineageKey, u64be(epoch), hash, u64be(this.max)),
    );
    return `cc_${hex(root)}`;
  }
}
