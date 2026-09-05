import { describe, expect, test } from "vitest";

import { freezeNormalizedTreeWithEstimate, normalizeCopy } from "../../src/runtime/codec";

describe("frozen tree sharing", () => {
  /**
   * Shareability is a property of each subtree, not of the walk. The read cache
   * hands a shareable value straight to a caller and copies an unshareable one,
   * so a walk that carried one subtree's binary verdict forward would silently
   * start copying rows that never held any.
   */
  test("a subtree holding binary leaves its siblings shareable", () => {
    const binary = { blob: new Uint8Array([1, 2, 3]).buffer };
    const clean = { channel: "general", sequence: 1 };
    const frozen = freezeNormalizedTreeWithEstimate({ binary, clean });

    expect(frozen.shareable).toBe(false);
    expect(normalizeCopy(clean)).toBe(clean);
    expect(normalizeCopy(binary)).not.toBe(binary);
  });

  test("the sibling order does not decide who stays shareable", () => {
    const clean = { channel: "general", sequence: 1 };
    const binary = { blob: new Uint8Array([4, 5]).buffer };
    freezeNormalizedTreeWithEstimate({ clean, binary });

    expect(normalizeCopy(clean)).toBe(clean);
    expect(normalizeCopy(binary)).not.toBe(binary);
  });

  test("a tree with no binary is shareable whole", () => {
    const tree = { rows: [{ body: "a" }, { body: "b" }] };
    const frozen = freezeNormalizedTreeWithEstimate(tree);

    expect(frozen.shareable).toBe(true);
    expect(frozen.bytes).toBeGreaterThan(0);
    expect(normalizeCopy(tree)).toBe(tree);
    expect(Object.isFrozen(tree.rows[0])).toBe(true);
  });
});
