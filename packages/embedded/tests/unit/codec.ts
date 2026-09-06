import { describe, expect, test } from "vitest";

import { equals, freezeNormalizedTreeWithEstimate, normalizeCopy } from "../../src/runtime/codec";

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

describe("normalized copies", () => {
  /**
   * `normalizeCopy` exists so a caller cannot reach state anyone else holds, and
   * it hands a subtree back by reference only when that subtree is frozen. The
   * root has always taken that shortcut; the inner walk takes it too, which is
   * what keeps a result assembled from cached rows from being rebuilt on every
   * read that validates a return value. Widening the condition past *frozen*
   * would alias something a caller can still mutate.
   */
  test("a value that is not frozen is copied rather than aliased", () => {
    const source = { count: 1, nested: { body: "a" } };
    const copied = normalizeCopy(source) as typeof source;

    expect(copied).not.toBe(source);
    expect(copied.nested).not.toBe(source.nested);
    source.nested.body = "changed";
    expect(copied.nested.body).toBe("a");
  });

  test("a frozen subtree is handed back by reference", () => {
    const row = normalizeCopy({ body: "a", sequence: 1 }) as Record<string, unknown>;
    freezeNormalizedTreeWithEstimate(row);
    const wrapped = normalizeCopy([row]) as Record<string, unknown>[];

    expect(wrapped[0]).toBe(row);
    expect(Object.isFrozen(wrapped[0])).toBe(true);
  });

  test("a subtree holding binary is copied, because binary is never shareable", () => {
    const holder = normalizeCopy({ blob: new Uint8Array([1, 2, 3]).buffer }) as Record<
      string,
      unknown
    >;
    const frozen = freezeNormalizedTreeWithEstimate(holder);

    expect(frozen.shareable).toBe(false);
    expect(normalizeCopy(holder)).not.toBe(holder);
  });
});

describe("value equality", () => {
  /**
   * `equals` skips the field-by-field walk when two arrays hold the very same
   * values, which is the ordinary case for a watcher rerun whose rows came back
   * from the read cache unchanged. The identity test has to be `Object.is`, not
   * `===`: the two disagree on exactly the pair that matters, since `-0 === 0`
   * is true while Convex orders them apart, and `===` would therefore report a
   * difference as equality — a mutation expectation wrongly accepted, not
   * merely a notification missed.
   */
  test("negative zero is not equal to zero, alone or inside an array", () => {
    expect(equals(-0, 0)).toBe(false);
    expect(equals([-0], [0])).toBe(false);
    expect(equals([1, -0], [1, 0])).toBe(false);
  });

  test("a NaN equals itself, which plain identity would deny", () => {
    expect(equals(Number.NaN, Number.NaN)).toBe(true);
    expect(equals([Number.NaN], [Number.NaN])).toBe(true);
  });

  test("arrays holding the same rows are equal, and one changed row is not", () => {
    const row = { body: "a", sequence: 1 };
    const other = { body: "b", sequence: 2 };

    expect(equals([row, other], [row, other])).toBe(true);
    expect(equals([row, other], [row, { body: "b", sequence: 2 }])).toBe(true);
    expect(equals([row, other], [row, { body: "changed", sequence: 2 }])).toBe(false);
    expect(equals([row, other], [row])).toBe(false);
  });

  test("a bigint is not equal to the number with the same value", () => {
    expect(equals(1n, 1)).toBe(false);
    expect(equals([1n], [1])).toBe(false);
  });
});
