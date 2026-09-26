import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { compareValues, type Value } from "convex/values";
import { expect, test } from "vitest";

import { IndexKey } from "../../src/server/key";
import { settings } from "../testkit/merge/history";

const sign = (value: number): number => Math.sign(value);

const nan = (bits: bigint): number => {
  const view = new DataView(new ArrayBuffer(8));
  view.setBigUint64(0, bits);
  return view.getFloat64(0);
};

/** Where encodings part: signed zeros, both NaN signs, infinities, int64 extremes, NUL bytes. */
const scalar: gs.Generator<Value> = gs.oneOf<Value>(
  gs.just(null),
  gs.bigIntegers({ minValue: -(2n ** 63n), maxValue: 2n ** 63n - 1n }),
  gs.sampledFrom<Value>([0n, -1n, 1n, -(2n ** 63n), 2n ** 63n - 1n]),
  gs.floats(),
  gs.sampledFrom<Value>([0, -0, Infinity, -Infinity, NaN, nan(0xfff8000000000000n)]),
  gs.booleans(),
  gs.text({ maxSize: 4 }),
  gs.sampledFrom<Value>(["", "\u0000", "a", "a\u0000", "a\u0000b", "\u{10000}", "￿"]),
  // A copy: a drawn buffer may be a view of Node's shared pool, which later allocations rewrite.
  gs.binary({ maxSize: 4 }).map((bytes) => Uint8Array.from(bytes).buffer),
);

const value = (depth: number): gs.Generator<Value> =>
  depth === 0
    ? scalar
    : gs.oneOf<Value>(
        scalar,
        gs.arrays(value(depth - 1), { maxSize: 3 }),
        gs
          .maps(gs.sampledFrom(["a", "b", "ab", "B"]), value(depth - 1), { maxSize: 3 })
          .map((entries) => Object.fromEntries(entries)),
      );

const element = gs.oneOf<Value | undefined>(gs.just(undefined), value(2));

const wellFormed = (candidate: unknown): boolean =>
  typeof candidate === "string"
    ? candidate.isWellFormed()
    : Array.isArray(candidate)
      ? candidate.every(wellFormed)
      : typeof candidate === "object" && candidate !== null && !(candidate instanceof ArrayBuffer)
        ? Object.values(candidate).every(wellFormed)
        : true;

const convexOrder = (
  left: readonly (Value | undefined)[],
  right: readonly (Value | undefined)[],
) => {
  for (let index = 0; index < left.length; index += 1) {
    const order = compareValues(left[index], right[index]);
    if (order !== 0) return order;
  }
  return 0;
};

test("index keys compare as Convex orders the tuples they encode", () => {
  hegel.test((tc) => {
    const width = tc.draw(gs.integers({ minValue: 1, maxValue: 3 }));
    const left = tc.draw(gs.arrays(element, { minSize: width, maxSize: width }));
    const right = left.map((kept) => tc.draw(gs.oneOf(gs.just(kept), element)));
    tc.assume(wellFormed(left) && wellFormed(right));
    expect(sign(IndexKey.compare(IndexKey.encode(left), IndexKey.encode(right)))).toBe(
      sign(convexOrder(left, right)),
    );
  }, settings(2_000));
});

test("a bound built from a prefix sorts after every key that extends it, and below() just below its key", () => {
  hegel.test((tc) => {
    const prefix = tc.draw(value(1));
    const rest = tc.draw(value(1));
    tc.assume(wellFormed(prefix) && wellFormed(rest));
    const key = IndexKey.encode([prefix, rest, 1, "id"]);
    const start = IndexKey.encode([prefix]);
    expect(IndexKey.compare(start, key)).toBeLessThan(0);
    expect(IndexKey.compare(IndexKey.above(start), key)).toBeGreaterThan(0);
    expect(IndexKey.compare(IndexKey.below(key), key)).toBeLessThan(0);
  }, settings(500));
});

test("a string or bytes element that another extends by NUL sorts first whatever follows it", () => {
  const nul = new Uint8Array([0x61, 0x00]).buffer;
  const pairs: Array<[Value[], Value[]]> = [
    [
      ["a", "z"],
      ["a\u0000", "a"],
    ],
    [
      [new Uint8Array([0x61]).buffer, 9n],
      [nul, null],
    ],
    [[["a", "z"]], [["a\u0000"]]],
    [[{ a: "a", b: 1 }], [{ a: "a\u0000" }]],
  ];
  for (const [left, right] of pairs) {
    expect(sign(convexOrder(left, right))).toBe(-1);
    expect(sign(IndexKey.compare(IndexKey.encode(left), IndexKey.encode(right)))).toBe(-1);
  }
});

const ALPHABET = "0123456789abcdefghjkmnpqrstvwxyz";

/** A document id as the backend encodes it: base32 of the table number, internal id and footer. */
const documentId = (table: number, internal: Uint8Array, footer: Uint8Array): string => {
  const varint: number[] = [];
  for (let rest = table; ; rest = Math.floor(rest / 128)) {
    varint.push(rest < 128 ? rest : (rest % 128) | 0x80);
    if (rest < 128) break;
  }
  let text = "";
  let buffer = 0;
  let bits = 0;
  for (const byte of [...varint, ...internal, ...footer]) {
    buffer = (buffer << 8) | byte;
    bits += 8;
    while (bits >= 5) {
      text += ALPHABET[(buffer >> (bits - 5)) & 31];
      bits -= 5;
    }
    buffer &= (1 << bits) - 1;
  }
  return bits > 0 ? text + ALPHABET[(buffer << (5 - bits)) & 31] : text;
};

const byteOrder = (left: Uint8Array, right: Uint8Array): number => {
  for (let index = 0; index < left.length; index += 1) {
    const difference = (left[index] ?? 0) - (right[index] ?? 0);
    if (difference !== 0) return difference;
  }
  return 0;
};

test("rows with equal index values and creation time order by internal id, as the backend's index does", () => {
  hegel.test((tc) => {
    const table = tc.draw(gs.sampledFrom([1, 17, 127, 128, 10_000, 2 ** 28]));
    const prefix = tc.draw(gs.arrays(value(1), { maxSize: 2 }));
    tc.assume(wellFormed(prefix));
    const creation = tc.draw(gs.floats({ minValue: 0, maxValue: 2e12 }));
    const internal = gs.binary({ minSize: 16, maxSize: 16 });
    const left = tc.draw(internal);
    const right = tc.draw(gs.oneOf(gs.just(left), internal));
    const footer = gs.binary({ minSize: 2, maxSize: 2 });
    const key = (id: Uint8Array) =>
      IndexKey.encode([...prefix, creation, documentId(table, id, tc.draw(footer))]);
    const ordered = sign(byteOrder(left, right));
    if (ordered === 0) return;
    expect(sign(IndexKey.compare(key(left), key(right)))).toBe(ordered);
  }, settings(2_000));
});
