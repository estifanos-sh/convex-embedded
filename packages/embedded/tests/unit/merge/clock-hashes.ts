import { UNSCOPED_LINEAGE } from "../../../src/merge/frame";
import { describe, expect, test, vi } from "vitest";

import { Clock, Context, type ContextLeaf } from "../../../src/merge/clock";
import { hex } from "../../../src/merge/identity";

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
 * An author offline for a long run over a wide clock, as `crates/merge/src/engine/
 * closure_scale_tests.rs` states it: each group one leaf past its predecessor's cut, none authored
 * on the receiver's whole clock. Verifying a root hashes its new leaf's path, not the cut.
 */
describe("root verification", () => {
  test("hashes a context's new leaves, not its cut", () => {
    const clock = new Clock(1n, UNSCOPED_LINEAGE);
    const actors = Array.from({ length: WIDE }, (_, index) => actor(index));
    const empty = new Context([]);
    for (const each of actors) {
      const id = hex(each);
      expect(
        clock.advance(
          { id: `${id}:0`, actorId: id, counter: "0" },
          empty.root(1n, UNSCOPED_LINEAGE),
          empty,
        ),
      ).toBeDefined();
    }
    const base: ContextLeaf[] = actors.map((each) => ({ actor: each, counter: 0n, height: 1n }));
    const sibling = new Context(base);
    const first = hex(actors[0] ?? new Uint8Array(16));
    expect(
      clock.advance(
        { id: `${first}:1`, actorId: first, counter: "1" },
        sibling.root(1n, UNSCOPED_LINEAGE),
        sibling,
      ),
    ).toBeDefined();
    const offline = actors[1] ?? new Uint8Array(16);
    const id = hex(offline);
    let previous = sibling;
    const run = Array.from({ length: RUN }, (_, index) => {
      const counter = index + 1;
      const leaves = base.map((leaf, at) =>
        at === 1 && counter > 1
          ? { actor: offline, counter: BigInt(counter - 1), height: BigInt(counter) }
          : leaf,
      );
      const authored = new Context(leaves);
      const root = authored.root(1n, UNSCOPED_LINEAGE, previous);
      previous = authored;
      return { counter, context: new Context(leaves), root };
    });
    counted.hashes = 0;
    for (const { counter, context, root } of run) {
      const resolved = clock.advance(
        { id: `${id}:${counter}`, actorId: id, counter: `${counter}` },
        root,
        context,
      );
      expect(resolved, `${id}:${counter}`).toBeDefined();
    }
    const spent = counted.hashes;
    console.info(`offline run: ${RUN} groups over ${WIDE} actors, ${spent} hashes`);
    expect(spent).toBeLessThanOrEqual(RUN * 160);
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
