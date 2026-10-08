import { canonicalJson, hashValue } from "../../src/lib/hash";
import { Pointer } from "../../src/lib/pointer";
import { commitTsPlaceholder } from "../../src/lib/commit";
import { Value } from "../../src/runtime/value";

const MAX_INT64 = (1n << 63n) - 1n;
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

  test("a frozen view still rejects invalid nested values", () => {
    const value = { [Value.view]: true, nested: { integer: 1n << 63n } };
    Value.freeze(value);

    expect(() => Value.check(value)).toThrow("value.nested.integer");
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

  /**
   * A query returns a fresh envelope around rows the store already froze. Copying costs what
   * the caller could otherwise mutate: the envelope, never the frozen rows inside it.
   */
  test("an unfrozen envelope around frozen rows copies only the envelope", () => {
    const rows = Array.from({ length: 3 }, (_, index) => ({ body: `row ${index}`, tags: ["a"] }));
    Value.freeze(rows[0]);
    Value.freeze(rows[1]);
    const binary = { blob: new Uint8Array([1]).buffer, body: "b" };
    Value.freeze(binary);
    const envelope = { page: [...rows, binary], isDone: false };
    const copied = Value.check(envelope) as { page: Record<string, unknown>[] };

    expect(copied).not.toBe(envelope);
    expect(copied.page).not.toBe(envelope.page);
    expect(copied.page[0]).toBe(rows[0]);
    expect(copied.page[1]).toBe(rows[1]);
    expect(copied.page[2]).not.toBe(rows[2]);
    expect(copied.page[3]).not.toBe(binary);
    expect(copied.page[3]?.["blob"]).not.toBe(binary.blob);
    expect(Value.equal(copied, envelope)).toBe(true);
  });

  test("a frozen row holding an unfrozen subtree is copied down to it", () => {
    const inner = { body: "a" };
    const row = Object.freeze({ inner, label: Object.freeze({ name: "x" }) });
    const copied = Value.check({ row }) as { row: typeof row };

    expect(copied.row).not.toBe(row);
    expect(copied.row.inner).not.toBe(inner);
    expect(copied.row.label).toBe(row.label);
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

  test("a document spelled like the pending commit marker compares by its content", () => {
    expect(Value.equal({ kind: "commitTs", x: 1 }, { kind: "commitTs", x: 2 })).toBe(false);
    expect(Value.equal({ kind: "commitTs" }, { kind: "commitTs" })).toBe(true);
    expect(Value.compare({ kind: "commitTs" }, MAX_INT64)).toBe(1);
  });

  test("a bigint is not equal to the number with the same value", () => {
    expect(Value.equal(1n, 1)).toBe(false);
    expect(Value.equal([1n], [1])).toBe(false);
  });
});

describe("codec round-trips", () => {
  /** A Convex value holding every kind and marker the codec knows. */
  const maximal = () => ({
    negativeZero: -0,
    nan: Number.NaN,
    infinity: Number.POSITIVE_INFINITY,
    negativeInfinity: Number.NEGATIVE_INFINITY,
    seventeenDigits: 1758400000000.5159,
    subnormal: 5e-324,
    max: Number.MAX_VALUE,
    large: 1e21,
    tiny: 1e-7,
    integer: 42,
    unsafe: 2 ** 53 + 2,
    bigint: 9007199254740993n,
    minInt: -(1n << 63n),
    maxInt: (1n << 63n) - 1n,
    zeroBigint: 0n,
    bytes: new Uint8Array([0, 1, 2, 255]).buffer,
    emptyBytes: new ArrayBuffer(0),
    emptyString: "",
    astral: "e\u0301 \u{1F600} \u{10FFFF}",
    escapes: 'quote " backslash \\ newline \n tab \t nul \u0000 del \u007f',
    dollarValue: "$integer",
    truthy: true,
    falsy: false,
    nothing: null,
    emptyArray: [],
    emptyObject: {},
    nested: { list: [{ deep: [1n, -0, null, "x", { key: "$float" }] }] },
  });

  test("encode then decode is the identity over every value kind", () => {
    const value = maximal();
    expect(Value.decode(Value.encode(value))).toEqual(value);
    expect(Value.equal(Value.decode(Value.encode(value)), value)).toBe(true);
  });

  test("a stored document revives to the value it was encoded from", () => {
    const value = maximal();
    const doc: Record<string, unknown> = JSON.parse(Value.encode(value));
    Value.revive(doc);
    expect(doc).toEqual(value);
  });

  test("a clone is equal to and independent of its source, views becoming buffers", () => {
    const value = { ...maximal(), view: new Uint8Array([9, 8, 7]) };
    const clone = Value.clone(value);
    expect(clone).toEqual({ ...maximal(), view: new Uint8Array([9, 8, 7]).buffer });
    expect(clone.bytes).not.toBe(value.bytes);
    expect(clone.nested).not.toBe(value.nested);
  });

  test("a resolved tree keeps every value that was not the pending timestamp", () => {
    const value = { ...maximal(), stamp: commitTsPlaceholder, list: [commitTsPlaceholder, 1n] };
    expect(Value.resolve(value, 7n)).toEqual({ ...maximal(), stamp: 7n, list: [7n, 1n] });
  });
});

describe("object keys are data", () => {
  /** A document whose keys name prototype machinery, as JSON text decodes it: every key own. */
  const hostile = (): Record<string, unknown> =>
    JSON.parse('{"__proto__":{"polluted":true},"constructor":"c","prototype":"p","safe":1}');
  const unpolluted = () => {
    expect(({} as { polluted?: unknown }).polluted).toBeUndefined();
    expect(Object.prototype).not.toHaveProperty("polluted");
  };

  test("clone, resolve and the Convex codecs keep prototype-named keys as own data", () => {
    for (const copy of [
      Value.clone(hostile()),
      Value.resolve(hostile(), 1n),
      Value.convex(Value.convexJson(hostile())) as Record<string, unknown>,
      Value.decode(Value.encode(hostile())) as Record<string, unknown>,
    ]) {
      expect(Object.getPrototypeOf(copy)).toBe(Object.prototype);
      expect(Object.getOwnPropertyDescriptor(copy, "__proto__")?.value).toEqual({ polluted: true });
      expect(Object.hasOwn(copy, "constructor")).toBe(true);
      expect(Object.hasOwn(copy, "prototype")).toBe(true);
    }
    unpolluted();
  });

  test("a document's __proto__ field is part of its hash", async () => {
    expect(canonicalJson(hostile())).toContain('"__proto__"');
    expect(await hashValue(hostile())).not.toBe(
      await hashValue(JSON.parse('{"constructor":"c","prototype":"p","safe":1}')),
    );
    unpolluted();
  });

  test("a pointer reads and writes only the tree's own properties", () => {
    const tree = { row: {} };
    expect(Pointer.read(tree, "/row/__proto__")).toBeUndefined();
    Pointer.write(tree, "/row/__proto__/polluted", true);
    Pointer.write(tree, "/row/__proto__", "data");
    expect(Object.getPrototypeOf(tree.row)).toBe(Object.prototype);
    expect(Object.getOwnPropertyDescriptor(tree.row, "__proto__")?.value).toBe("data");
    expect(Pointer.read(tree, "/row/__proto__")).toBe("data");
    unpolluted();
  });
});
