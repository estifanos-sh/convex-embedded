import { UNSCOPED_LINEAGE } from "../../../src/merge/frame";
import { describe, expect, test, vi } from "vitest";

import { Clock, Context, type ContextLeaf, Witness } from "../../../src/merge/clock";
import { u64be } from "../../../src/merge/bytes";
import { concat, hex } from "../../../src/merge/identity";

const counted = vi.hoisted(() => ({ hashes: 0 }));

vi.mock("../../../src/merge/hash", async (importOriginal) => {
  const original = await importOriginal<typeof import("../../../src/merge/hash")>();
  return {
    ...original,
    sha256Sync: (bytes: Uint8Array) => {
      counted.hashes += 1;
      return original.sha256Sync(bytes);
    },
  };
});

const WIDE = 1_024;
const RUN = 256;

const actor = (index: number): Uint8Array => {
  const bytes = new Uint8Array(16);
  bytes[0] = 0xd0;
  new DataView(bytes.buffer).setBigUint64(8, BigInt(index + 1), false);
  return bytes;
};

/**
 * An author offline for a long run over a wide clock: each group stands on its own previous one and
 * names nothing else, so its witness is its predecessor alone. Verifying a root hashes the one leaf
 * that moved and its branches, not the cut.
 */
describe("root verification", () => {
  test("hashes a context's moved leaf, not its cut", () => {
    const clock = new Clock(1n, UNSCOPED_LINEAGE);
    const actors = Array.from({ length: WIDE }, (_, index) => actor(index));
    const root = (leaves: readonly ContextLeaf[]) => new Context(leaves).root(1n, UNSCOPED_LINEAGE);
    for (const each of actors) {
      const id = hex(each);
      const placed = clock.advance(
        { id: `${id}:0`, actorId: id, counter: "0" },
        root([]),
        Witness.EMPTY,
      );
      expect(placed !== undefined && !("refused" in placed)).toBe(true);
    }
    const base: ContextLeaf[] = actors.map((each) => ({ actor: each, counter: 0n, height: 1n }));
    const offline = actors[1] ?? new Uint8Array(16);
    const id = hex(offline);
    const run = Array.from({ length: RUN }, (_, index) => {
      const counter = index + 1;
      const leaves = base.map((leaf, at) =>
        at === 1 && counter > 1
          ? { actor: offline, counter: BigInt(counter - 1), height: BigInt(counter) }
          : leaf,
      );
      const witness =
        counter === 1
          ? Witness.full(leaves)
          : new Witness(concat(offline, u64be(BigInt(counter - 1))), []);
      return { counter, witness, root: root(leaves) };
    });
    let spent = 0;
    for (const { counter, witness, root: claimed } of run) {
      counted.hashes = 0;
      const resolved = clock.advance(
        { id: `${id}:${counter}`, actorId: id, counter: `${counter}` },
        claimed,
        witness,
      );
      expect(resolved !== undefined && !("refused" in resolved), `${id}:${counter}`).toBe(true);
      if (counter > 1) spent += counted.hashes;
    }
    console.info(`offline run: ${RUN} groups over ${WIDE} actors, ${spent} hashes`);
    // One leaf, its branches (~log2 of the width) and the root digest per group.
    expect(spent).toBeLessThanOrEqual((RUN - 1) * 14);
  }, 60_000);
});

describe("the trie is path-compressed", () => {
  test("a whole context hashes each leaf and each branch once: 2A - 1 nodes and its digest", () => {
    for (const width of [10, 100, 1_000, 4_096]) {
      const leaves: ContextLeaf[] = Array.from({ length: width }, (_, index) => ({
        actor: actor(index),
        counter: 7n,
        height: 8n,
      }));
      counted.hashes = 0;
      new Context(leaves).root(1n, UNSCOPED_LINEAGE);
      expect(counted.hashes, `${width} actors`).toBe(2 * width);
    }
  });

  test("a root binds the field: the same leaves digest differently for another lineage", () => {
    const leaves: ContextLeaf[] = [{ actor: actor(0), counter: 0n, height: 1n }];
    const field = new Uint8Array(32).fill(0x5a);
    expect(new Context(leaves).root(1n, field)).not.toBe(
      new Context(leaves).root(1n, UNSCOPED_LINEAGE),
    );
    expect(new Clock(1n, field).root).not.toBe(new Clock(1n, UNSCOPED_LINEAGE).root);
  });
});
