import { Value } from "../../src/runtime/value";
import { describe, expect, test } from "vitest";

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
    const frozen = Value.freeze({ binary, clean });

    expect(frozen.shareable).toBe(false);
    expect(Value.check(clean)).toBe(clean);
    expect(Value.check(binary)).not.toBe(binary);
  });

  test("the sibling order does not decide who stays shareable", () => {
    const clean = { channel: "general", sequence: 1 };
    const binary = { blob: new Uint8Array([4, 5]).buffer };
    Value.freeze({ clean, binary });

    expect(Value.check(clean)).toBe(clean);
    expect(Value.check(binary)).not.toBe(binary);
  });

  test("a tree with no binary is shareable whole", () => {
    const tree = { rows: [{ body: "a" }, { body: "b" }] };
    const frozen = Value.freeze(tree);

    expect(frozen.shareable).toBe(true);
    expect(frozen.bytes).toBeGreaterThan(0);
    expect(Value.check(tree)).toBe(tree);
    expect(Object.isFrozen(tree.rows[0])).toBe(true);
  });
});

describe("normalized copies", () => {
  /**
   * `Value.check` exists so a caller cannot reach state anyone else holds. It
   * declines to copy only a tree that is frozen throughout and holds no binary:
   * a buffer cannot be frozen, and an unfrozen subtree is something a caller can
   * still mutate.
   */
  test("a value that is not frozen is copied rather than aliased", () => {
    const source = { count: 1, nested: { body: "a" } };
    const copied = Value.check(source) as typeof source;

    expect(copied).not.toBe(source);
    expect(copied.nested).not.toBe(source.nested);
    source.nested.body = "changed";
    expect(copied.nested.body).toBe("a");
  });

  test("a subtree holding binary is copied, because binary is never shareable", () => {
    const holder = Value.check({ blob: new Uint8Array([1, 2, 3]).buffer }) as Record<
      string,
      unknown
    >;
    const frozen = Value.freeze(holder);

    expect(frozen.shareable).toBe(false);
    expect(Value.check(holder)).not.toBe(holder);
  });
});

describe("value equality", () => {
  /**
   * `Value.equal` skips the field-by-field walk when two arrays hold the very same
   * values, which is the ordinary case for a watcher rerun whose rows came back
   * from the read cache unchanged. The identity test has to be `Object.is`, not
   * `===`: the two disagree on exactly the pair that matters, since `-0 === 0`
   * is true while Convex orders them apart, and `===` would therefore report a
   * difference as equality — a mutation expectation wrongly accepted, not
   * merely a notification missed.
   */
  test("negative zero is not equal to zero, alone or inside an array", () => {
    expect(Value.equal(-0, 0)).toBe(false);
    expect(Value.equal([-0], [0])).toBe(false);
    expect(Value.equal([1, -0], [1, 0])).toBe(false);
  });

  test("a NaN Value.equal itself, which plain identity would deny", () => {
    expect(Value.equal(Number.NaN, Number.NaN)).toBe(true);
    expect(Value.equal([Number.NaN], [Number.NaN])).toBe(true);
  });

  test("arrays holding the same rows are equal, and one changed row is not", () => {
    const row = { body: "a", sequence: 1 };
    const other = { body: "b", sequence: 2 };

    expect(Value.equal([row, other], [row, other])).toBe(true);
    expect(Value.equal([row, other], [row, { body: "b", sequence: 2 }])).toBe(true);
    expect(Value.equal([row, other], [row, { body: "changed", sequence: 2 }])).toBe(false);
    expect(Value.equal([row, other], [row])).toBe(false);
  });

  test("a bigint is not equal to the number with the same value", () => {
    expect(Value.equal(1n, 1)).toBe(false);
    expect(Value.equal([1n], [1])).toBe(false);
  });
});
