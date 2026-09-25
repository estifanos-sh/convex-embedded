import { expect, test, vi } from "vitest";

import { Tree, type TreeRead, type TreeUpdate } from "../../../src/component/merge/tree";

const counted = vi.hoisted(() => ({ keys: 0 }));

vi.mock("../../../src/lib/sha", async (importOriginal) => {
  const original = await importOriginal<typeof import("../../../src/lib/sha")>();
  const page = new TextEncoder().encode("arena/page\0");
  return {
    ...original,
    sha256Digest: (bytes: Uint8Array) => {
      if (!page.every((byte, at) => bytes[at] === byte)) counted.keys += 1;
      return original.sha256Digest(bytes);
    },
  };
});

class Pages {
  readonly pages = new Map<string, ArrayBuffer>();
  root = Tree.empty;

  read: TreeRead = async (ranges) => {
    const out = new Map<string, ArrayBuffer>();
    for (const [first, last] of ranges) {
      for (const [position, bytes] of this.pages) {
        if (position >= first && position <= last) out.set(position, bytes);
      }
    }
    return out;
  };

  apply(next: TreeUpdate): void {
    for (const position of next.removed) this.pages.delete(position);
    for (const [position, bytes] of next.written) this.pages.set(position, bytes.slice().buffer);
    this.root = next.root;
  }
}

const batch = (from: number, count: number) =>
  new Map(
    Array.from(
      { length: count },
      (_, index) => [`k${from + index}`, () => "x".repeat(40)] as const,
    ),
  );

/**
 * A key's position is its hash, taken once per key an update or read touches: splitting a leaf
 * past its bounds, level after level, and reading a leaf back place each key without hashing it
 * again. So an update's key hashes are the keys it changes and the entries of the leaves it reads.
 */
test("an update hashes each key it touches once, however deep its leaf splits", async () => {
  for (const count of [640, 6_400]) {
    const tree = new Pages();
    counted.keys = 0;
    tree.apply(await Tree.update(tree.root, batch(0, count), tree.read));
    expect(counted.keys).toBe(count);
    counted.keys = 0;
    const entries = await Tree.entries(tree.root, tree.read);
    expect(counted.keys).toBe(entries.length);
  }
});

/**
 * Reading a whole tree checks every leaf's shape against its parent's subtree totals: the work
 * grows with the leaves, not with leaves × leaves.
 */
test("reading a whole tree checks its shape in work linear in its leaves", async () => {
  const probes: number[] = [];
  const sizes = [2_000, 20_000];
  for (const count of sizes) {
    const tree = new Pages();
    tree.apply(await Tree.update(tree.root, batch(0, count), tree.read));
    const startsWith = vi.spyOn(String.prototype, "startsWith");
    try {
      await Tree.entries(tree.root, tree.read);
      probes.push(startsWith.mock.calls.length);
    } finally {
      startsWith.mockRestore();
    }
  }
  const [small = 0, large = 0] = probes;
  console.info(JSON.stringify({ sizes, probes }));
  expect(large).toBeLessThanOrEqual(2 * 10 * Math.max(small, 1));
}, 120_000);
