/**
 * The clock's physical representation: a compressed binary Patricia trie.
 *
 * The causal context is semantically a 128-level sparse Merkle trie, one level per bit of an actor
 * id. Stored that way it would cost 129 rows per actor, nearly all of them describing subtrees that
 * contain nothing. This stores only the nodes that branch — one leaf per actor and one branch per
 * divergence, so a 4,096-actor clock occupies 8,191 rows rather than half a million.
 *
 * The compression is physical only. Every branch still commits to the *exact* full-depth sparse
 * hash its uncompressed form would have, by folding the skipped unary levels back in against the
 * empty ladder. That is what keeps the root comparable with a replica that stored it differently,
 * and it is why the summary is recomputed on read rather than trusted from the row.
 */

import { sha256 } from "./hash.js";
import { concat } from "./identity.js";

const encoder = new TextEncoder();

const LEAF_DOMAIN = encoder.encode("convex-crdt/clock-patricia-leaf/v1\0");
const BRANCH_DOMAIN = encoder.encode("convex-crdt/clock-patricia-branch/v1\0");
const NODE_REF_DOMAIN = encoder.encode("convex-crdt/clock-patricia-node-ref/v1\0");

const DEPTH = 128;

export type PatriciaEntry = {
  readonly actor: Uint8Array;
  readonly counter: bigint;
  readonly height: bigint;
};

export type PatriciaNode = {
  readonly nodeRef: Uint8Array;
  readonly bytes: Uint8Array;
  /** The exact hash this subtree would have in the uncompressed 128-level trie. */
  readonly semanticHash: Uint8Array;
  readonly maximumHeight: bigint;
  readonly children: readonly [PatriciaNode, PatriciaNode] | null;
  readonly actor: Uint8Array | null;
};

const u8 = (value: number): Uint8Array => Uint8Array.of(value);

const u32be = (value: number): Uint8Array => {
  const bytes = new Uint8Array(4);
  new DataView(bytes.buffer).setUint32(0, value, false);
  return bytes;
};

const u64be = (value: bigint): Uint8Array => {
  const bytes = new Uint8Array(8);
  new DataView(bytes.buffer).setBigUint64(0, value, false);
  return bytes;
};

export const patriciaBit = (actor: Uint8Array, depth: number): number =>
  (actor[depth >> 3]! >> (7 - (depth & 7))) & 1;

/**
 * The 129 empty-subtree hashes, one per level.
 *
 * An empty subtree's contents are known — it has none — so its hash depends only on its depth.
 * Hashing the depth in is what stops an empty subtree at one level standing in for another.
 */
export const emptyLadder = async (): Promise<readonly Uint8Array[]> => {
  const ladder: Uint8Array[] = [];
  for (let level = 0; level <= DEPTH; level += 1)
    ladder.push(await sha256(Uint8Array.of(2, level)));
  return ladder;
};

export const nodeRef = async (bytes: Uint8Array): Promise<Uint8Array> =>
  sha256(concat(NODE_REF_DOMAIN, u32be(bytes.length), bytes));

/** Fold one subtree hash up through the unary levels a compressed branch skipped. */
const fold = async (
  hash: Uint8Array,
  actor: Uint8Array,
  from: number,
  to: number,
  maximum: bigint,
  empty: readonly Uint8Array[],
): Promise<Uint8Array> => {
  let current = hash;
  for (let depth = from - 1; depth >= to; depth -= 1) {
    const sibling = empty[depth + 1]!;
    current = await sha256(
      patriciaBit(actor, depth) === 0
        ? concat(u8(1), u8(depth), current, sibling, u64be(maximum))
        : concat(u8(1), u8(depth), sibling, current, u64be(maximum)),
    );
  }
  return current;
};

/**
 * Build the physical trie over a sorted, duplicate-free actor set.
 *
 * A node is created only where the set actually diverges, so every branch has exactly two children
 * and the tree has `2n - 1` nodes for `n` actors. A subtree is never encoded empty: an empty
 * subtree is spelled by its absence and by the empty ladder, not by a row.
 */
export const buildPatricia = async (
  entries: readonly PatriciaEntry[],
  startDepth: number,
  empty: readonly Uint8Array[],
): Promise<PatriciaNode> => {
  if (entries.length === 0) throw new Error("Patricia nodes never encode empty subtrees");
  if (entries.length === 1) {
    const entry = entries[0]!;
    const bytes = concat(LEAF_DOMAIN, entry.actor, u64be(entry.counter), u64be(entry.height));
    const leaf = await sha256(
      concat(u8(0), entry.actor, u64be(entry.counter), u64be(entry.height)),
    );
    return {
      nodeRef: await nodeRef(bytes),
      bytes,
      semanticHash: await fold(leaf, entry.actor, DEPTH, startDepth, entry.height, empty),
      maximumHeight: entry.height,
      children: null,
      actor: entry.actor,
    };
  }

  let divergence = startDepth;
  while (
    divergence < DEPTH &&
    entries.every(
      (entry) =>
        patriciaBit(entry.actor, divergence) === patriciaBit(entries[0]!.actor, divergence),
    )
  ) {
    divergence += 1;
  }
  if (divergence >= DEPTH) throw new Error("duplicate Patricia actor");

  let split = 0;
  while (split < entries.length && patriciaBit(entries[split]!.actor, divergence) === 0) split += 1;
  const left = await buildPatricia(entries.slice(0, split), divergence + 1, empty);
  const right = await buildPatricia(entries.slice(split), divergence + 1, empty);

  // The prefix is stored to its byte boundary with the unused low bits zeroed, so one prefix has
  // exactly one spelling and two nodes cannot differ only in bits nobody reads.
  const prefixLength = Math.ceil(divergence / 8);
  const prefix = entries[0]!.actor.slice(0, prefixLength);
  if (divergence % 8 !== 0) prefix[prefix.length - 1]! &= 0xff << (8 - (divergence % 8));

  const maximumHeight =
    left.maximumHeight > right.maximumHeight ? left.maximumHeight : right.maximumHeight;
  const bytes = concat(
    BRANCH_DOMAIN,
    u8(divergence),
    u8(prefix.length),
    prefix,
    left.nodeRef,
    left.semanticHash,
    u64be(left.maximumHeight),
    right.nodeRef,
    right.semanticHash,
    u64be(right.maximumHeight),
  );
  const branch = await sha256(
    concat(u8(1), u8(divergence), left.semanticHash, right.semanticHash, u64be(maximumHeight)),
  );
  return {
    nodeRef: await nodeRef(bytes),
    bytes,
    semanticHash: await fold(
      branch,
      entries[0]!.actor,
      divergence,
      startDepth,
      maximumHeight,
      empty,
    ),
    maximumHeight,
    children: [left, right],
    actor: null,
  };
};

export const countNodes = (node: PatriciaNode): number =>
  node.children === null ? 1 : 1 + countNodes(node.children[0]) + countNodes(node.children[1]);

export const maximumPath = (node: PatriciaNode): number =>
  node.children === null
    ? 1
    : 1 + Math.max(maximumPath(node.children[0]), maximumPath(node.children[1]));

/**
 * The physical nodes one receipt touches.
 *
 * A receipt changing `k` actors reads the union of their root-to-leaf paths and rewrites exactly
 * those same nodes — no more, because a node off every changed path still commits to a subtree that
 * did not move. Counting the union rather than the paths is the whole point: 64 actors in a
 * 4,096-actor trie share their upper levels, and a bound derived per path would be several times
 * the truth.
 */
export const touchedNodes = (node: PatriciaNode, changed: readonly Uint8Array[]): number => {
  const wanted = new Set(changed.map((actor) => hexOf(actor)));
  const seen = new Set<string>();
  const walk = (current: PatriciaNode, path: PatriciaNode[]): void => {
    const next = [...path, current];
    if (current.children === null) {
      if (wanted.has(hexOf(current.actor!))) for (const each of next) seen.add(hexOf(each.nodeRef));
      return;
    }
    walk(current.children[0], next);
    walk(current.children[1], next);
  };
  walk(node, []);
  return seen.size;
};

const hexOf = (bytes: Uint8Array): string =>
  Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");

/**
 * Verify a node against its own bytes.
 *
 * Both the reference and the committed child summaries are recomputed. A stored summary is a
 * convenience for readers, never authority: accepting one would let a corrupted row claim a subtree
 * it does not contain, and the corruption would then propagate into every root derived above it.
 */
export const verifyNode = async (node: PatriciaNode): Promise<boolean> => {
  if (hexOf(await nodeRef(node.bytes)) !== hexOf(node.nodeRef)) return false;
  if (node.children === null) {
    return node.bytes.length === LEAF_DOMAIN.length + 32 && startsWith(node.bytes, LEAF_DOMAIN);
  }
  if (!startsWith(node.bytes, BRANCH_DOMAIN)) return false;
  const prefixLength = node.bytes[BRANCH_DOMAIN.length + 1]!;
  let at = BRANCH_DOMAIN.length + 2 + prefixLength;
  for (const child of node.children) {
    const committedRef = node.bytes.subarray(at, at + 32);
    const committedHash = node.bytes.subarray(at + 32, at + 64);
    if (hexOf(committedRef) !== hexOf(child.nodeRef)) return false;
    if (hexOf(committedHash) !== hexOf(child.semanticHash)) return false;
    at += 72;
    if (!(await verifyNode(child))) return false;
  }
  return true;
};

const startsWith = (bytes: Uint8Array, prefix: Uint8Array): boolean =>
  prefix.every((byte, index) => bytes[index] === byte);

export { hexOf };
