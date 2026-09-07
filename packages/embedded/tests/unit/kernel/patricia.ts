import { readFileSync } from "node:fs";
import { createHash } from "node:crypto";

import { describe, expect, it } from "vitest";

import { clockRoot } from "../../../src/kernel/clock.js";
import {
  buildPatricia,
  countNodes,
  emptyLadder,
  hexOf,
  maximumPath,
  touchedNodes,
  nodeRef,
  verifyNode,
  type PatriciaEntry,
} from "../../../src/kernel/patricia.js";

const corpus = JSON.parse(
  readFileSync(
    new URL("../../../../../protocol/crdt/v1/hosted/durability.json", import.meta.url),
    "utf8",
  ),
) as {
  clockPatriciaCase: {
    actorSeedHex: string;
    actorCount: number;
    changedActorsPerReceipt: number;
    expected: Record<string, string | number>;
    mutants: string[];
  };
};

const spec = corpus.clockPatriciaCase;

/**
 * The fixture's actors, derived rather than listed.
 *
 * Sorting by actor bytes is what the trie requires and also what makes the reordering check
 * meaningful: the same set fed in any order must build the same tree.
 */
const entries = (count = spec.actorCount): PatriciaEntry[] => {
  const seed = Buffer.from(spec.actorSeedHex, "hex");
  const built = Array.from({ length: count }, (_unused, index) => {
    const at = Buffer.alloc(4);
    at.writeUInt32BE(index);
    const digest = createHash("sha256")
      .update(Buffer.from("convex-crdt/clock-patricia-fixture-actor/v1\0", "utf8"))
      .update(seed)
      .update(at)
      .digest();
    return {
      actor: new Uint8Array(digest.subarray(0, 16)),
      counter: BigInt(index + 1),
      height: BigInt((index % 257) + 1),
    };
  });
  return built.sort((left, right) => hexOf(left.actor).localeCompare(hexOf(right.actor)));
};

describe("the clock's compressed physical trie", { timeout: 600_000 }, () => {
  /** Built once: every assertion below is about the same tree, and building it is the slow part. */
  let shared: Awaited<ReturnType<typeof buildPatricia>> | undefined;
  let ladder: readonly Uint8Array[] | undefined;
  let all: PatriciaEntry[] | undefined;
  const tree = async () => {
    if (shared === undefined) {
      ladder = await emptyLadder();
      all = entries();
      shared = await buildPatricia(all, 0, ladder);
    }
    return { root: shared, empty: ladder!, all: all! };
  };

  it("occupies one row per actor and one per divergence, not one per level", async () => {
    const { root, empty, all } = await tree();

    expect(countNodes(root)).toBe(spec.expected.physicalNodes);
    // Every branch has exactly two children, so the tree is 2n-1 rows — against the 129 rows per
    // actor an uncompressed sparse trie would need, which for this clock is over half a million.
    expect(countNodes(root)).toBe(2 * spec.actorCount - 1);
    expect(maximumPath(root)).toBe(spec.expected.maximumPhysicalPath);

    const single = await buildPatricia(all.slice(0, 1), 0, empty);
    expect(countNodes(single)).toBe(spec.expected.oneActorPhysicalNodes);
  });

  it("commits the exact full-depth sparse hash the uncompressed trie would have", async () => {
    const { root, all } = await tree();
    expect(hexOf(root.semanticHash)).toBe(spec.expected.semanticRootHash);

    // The independently written sparse builder agrees, which is what makes the compression
    // physical: two replicas storing this clock differently still publish one root.
    const sparse = await clockRoot(all);
    expect(hexOf(sparse.hash)).toBe(spec.expected.semanticRootHash);
  });

  it("does not depend on the order the actors arrive in", async () => {
    // A small set is enough, and it must be genuinely reordered: the builder requires its input
    // sorted, so the reordering happens before the sort that feeds it. Reversing a sorted array
    // twice would compare a tree with itself.
    const empty = await emptyLadder();
    const natural = entries(256);
    const shuffled = [...natural];
    for (let index = shuffled.length - 1; index > 0; index -= 1) {
      const swap = (index * 7 + 3) % (index + 1);
      [shuffled[index], shuffled[swap]] = [shuffled[swap]!, shuffled[index]!];
    }
    expect(shuffled.map((entry) => hexOf(entry.actor))).not.toEqual(
      natural.map((entry) => hexOf(entry.actor)),
    );
    const resorted = [...shuffled].sort((left, right) =>
      hexOf(left.actor).localeCompare(hexOf(right.actor)),
    );
    const forwards = await buildPatricia(natural, 0, empty);
    const reordered = await buildPatricia(resorted, 0, empty);
    expect(hexOf(reordered.semanticHash)).toBe(hexOf(forwards.semanticHash));

    // And the fixture's own reordering claim holds for the full clock.
    const { root } = await tree();
    expect(hexOf(root.semanticHash)).toBe(spec.expected.reorderedSemanticRootHash);
  });

  it("touches only the union of the changed actors' paths", async () => {
    const { root, all } = await tree();
    const changed = all.slice(0, spec.changedActorsPerReceipt).map((entry) => entry.actor);

    const touched = touchedNodes(root, changed);
    expect(touched).toBe(spec.expected.receiptPhysicalReads);
    // Reads and writes are the same set: a receipt rewrites exactly the nodes it had to read, and
    // a node off every changed path still commits to a subtree that did not move.
    expect(spec.expected.receiptPhysicalWrites).toBe(spec.expected.receiptPhysicalReads);
    // Far below the sum of the paths, because the upper levels are shared — a bound derived per
    // path rather than over the union would be several times the truth.
    expect(touched).toBeLessThan(spec.changedActorsPerReceipt * maximumPath(root));
  });

  it("zeroes the prefix bits below the divergence, so one prefix has one spelling", async () => {
    // The prefix is copied from a member of the subtree and truncated to a byte boundary, so its
    // trailing bits are that member's and not the subtree's. Leaving them would make the node
    // reference depend on which member supplied them — two replicas holding the same logical trie
    // would then disagree about its identity.
    const { root } = await tree();
    const domain = new TextEncoder().encode("convex-crdt/clock-patricia-branch/v1\0").length;
    let branches = 0;
    const walk = (node: typeof root): void => {
      if (node.children === null) return;
      const divergence = node.bytes[domain]!;
      const prefixLength = node.bytes[domain + 1]!;
      expect(prefixLength).toBe(Math.ceil(divergence / 8));
      if (divergence % 8 !== 0) {
        const last = node.bytes[domain + 2 + prefixLength - 1]!;
        const unused = 8 - (divergence % 8);
        expect(last & ((1 << unused) - 1), `divergence ${divergence}`).toBe(0);
        branches += 1;
      }
      walk(node.children[0]);
      walk(node.children[1]);
    };
    walk(root);
    // Most divergences are not on a byte boundary, so this is checking something.
    expect(branches).toBeGreaterThan(100);
  });

  it("verifies every node against its own bytes rather than trusting a summary", async () => {
    const empty = await emptyLadder();
    const root = await buildPatricia(entries(64), 0, empty);
    expect(await verifyNode(root)).toBe(true);
  });
});

describe("what a corrupted physical node cannot claim", { timeout: 600_000 }, () => {
  const corrupt = (node: { bytes: Uint8Array }, at: number): void => {
    node.bytes[at] = node.bytes[at]! ^ 0x01;
  };

  it("refuses a branch whose committed child summary was altered", async () => {
    // `fakeSummary`: the row is made self-consistent — its reference is re-derived after the edit —
    // so only recomputing the child's own summary catches it. A reader that trusted the published
    // summary would let this corruption propagate into every root derived above it.
    const empty = await emptyLadder();
    const built = await buildPatricia(entries(2), 0, empty);
    const domain = new TextEncoder().encode("convex-crdt/clock-patricia-branch/v1\0").length;
    const prefixLength = built.bytes[domain + 1]!;
    corrupt(built, domain + 2 + prefixLength + 32);
    const relabelled = { ...built, nodeRef: await nodeRef(built.bytes) };
    // The node now hashes to its own bytes, and is still refused.
    expect(hexOf(await nodeRef(relabelled.bytes))).toBe(hexOf(relabelled.nodeRef));
    expect(await verifyNode(relabelled)).toBe(false);
  });

  it("refuses a corrupted node at any depth, not only at the root", async () => {
    const empty = await emptyLadder();
    const root = await buildPatricia(entries(4), 0, empty);
    expect(await verifyNode(root)).toBe(true);
    // `corruptDeepNode`: a node several levels down. Verification recurses, so depth is no refuge.
    const deep = root.children![0]!.children?.[0] ?? root.children![0]!;
    corrupt(deep, deep.bytes.length - 1);
    expect(await verifyNode(root)).toBe(false);
  });

  it("refuses a leaf whose bytes no longer frame a leaf", async () => {
    // `corruptNode`: the leaf's own content changed, so its reference cannot reproduce.
    const empty = await emptyLadder();
    const leaf = await buildPatricia(entries(1), 0, empty);
    corrupt(leaf, leaf.bytes.length - 1);
    expect(await verifyNode(leaf)).toBe(false);
  });
});
