import { expect, test, vi } from "vitest";

import { commitTsPlaceholder } from "../../src/runtime/value";
import { Reader } from "../../src/storage/reader";
import { Tag } from "../../src/storage/tag";
import { Writer } from "../../src/storage/writer";

/** The value encoding's own laws; the generated codec's laws and the parity with Rust cover it too. */

function encode(value: unknown): Uint8Array {
  const out = new Writer();
  out.value(value);
  return out.finish();
}

function decode(bytes: Uint8Array): unknown {
  const input = new Reader(bytes);
  const value = input.value();
  input.finish();
  return value;
}

test("every NaN encodes as one, and no other NaN decodes", () => {
  const other = new DataView(new ArrayBuffer(8));
  other.setUint32(0, 1, true);
  other.setUint32(4, 0x7ff80000, true);
  expect(encode(other.getFloat64(0, true))).toEqual(encode(Number.NaN));
  const forged = Uint8Array.of(Tag.FLOAT64, 0, 0, 0, 0, 0, 0, 0xf8, 0xff);
  expect(() => decode(forged)).toThrow("canonical NaN");
});

test("fields go in UTF-8 order, which differs from UTF-16 order past the surrogates", () => {
  const astral = "\u{10000}";
  const high = "￿";
  expect(astral < high).toBe(true);
  const bytes = encode({ [astral]: 1, [high]: 2 });
  const input = new Reader(bytes);
  expect(input.byte()).toBe(Tag.OBJECT);
  expect(input.count()).toBe(2);
  expect(input.str()).toBe(high);
  expect(decode(bytes)).toEqual({ [astral]: 1, [high]: 2 });
});

test("a field named __proto__ decodes as data, never as the object's prototype", () => {
  const fields = Object.defineProperty({}, "__proto__", {
    value: { polluted: true },
    enumerable: true,
  });
  const read = decode(encode(fields));
  expect(Object.getPrototypeOf(read)).toBe(Object.prototype);
  expect(Object.keys(Object(read))).toEqual(["__proto__"]);
});

test("an absent field is left out, and fields out of order or repeated are refused", () => {
  expect(decode(encode({ a: 1, b: undefined }))).toEqual({ a: 1 });
  const fields = (...names: string[]) => {
    const out = new Writer();
    out.byte(Tag.OBJECT);
    out.count(names.length);
    for (const name of names) {
      out.str(name);
      out.byte(Tag.NULL);
    }
    return out.finish();
  };
  expect(decode(fields("a", "b"))).toEqual({ a: null, b: null });
  expect(() => decode(fields("b", "a"))).toThrow(
    expect.objectContaining({ code: "EMBEDDED_INVARIANT" }),
  );
  expect(() => decode(fields("a", "a"))).toThrow(
    expect.objectContaining({ code: "EMBEDDED_INVARIANT" }),
  );
});

test("every kind round-trips, bytes as their own buffer and the placeholder as the one instance", () => {
  const value = {
    n: null,
    i: -(2n ** 63n),
    f: -0,
    t: true,
    s: "text",
    b: Uint8Array.of(1, 2, 3).buffer,
    a: [1, [2n]],
    c: commitTsPlaceholder,
  };
  const read = decode(encode(value));
  expect(read).toEqual(value);
  expect(Object.is(Reflect.get(Object(read), "f"), -0)).toBe(true);
  expect(Reflect.get(Object(read), "c")).toBe(commitTsPlaceholder);
  expect(() => encode(2n ** 63n)).toThrow(
    expect.objectContaining({ code: "EMBEDDED_INVALID_ARGUMENT" }),
  );
});

test("nesting past the depth limit is refused on both sides", () => {
  const nested = (depth: number) => {
    const out = new Writer();
    for (let level = 0; level < depth; level++) {
      out.byte(Tag.ARRAY);
      out.count(1);
    }
    out.byte(Tag.NULL);
    return out.finish();
  };
  expect(() => decode(nested(Tag.MAX_DEPTH))).not.toThrow();
  expect(() => decode(nested(Tag.MAX_DEPTH + 1))).toThrow(
    expect.objectContaining({ code: "EMBEDDED_INVARIANT" }),
  );
  let deep: unknown = null;
  for (let level = 0; level <= Tag.MAX_DEPTH; level++) deep = [deep];
  expect(() => encode(deep)).toThrow(
    expect.objectContaining({ code: "EMBEDDED_INVALID_ARGUMENT" }),
  );
});

/**
 * Every call carries names and ids: short ASCII text is written without a call into the encoder,
 * byte for byte what the encoder writes, and text that is not ASCII or not short still is.
 */
test("short ASCII text is written without the encoder, as the encoder would write it", () => {
  const encodeInto = vi.spyOn(TextEncoder.prototype, "encodeInto");
  try {
    const out = new Writer(1);
    for (const text of [
      "",
      "issues",
      "issueLabels|0123456789abcdef0123456789abcdef",
      "x".repeat(127),
    ])
      out.str(text);
    expect(encodeInto).not.toHaveBeenCalled();
    const bytes = out.finish();
    const input = new Reader(bytes);
    expect([input.str(), input.str(), input.str(), input.str()]).toEqual([
      "",
      "issues",
      "issueLabels|0123456789abcdef0123456789abcdef",
      "x".repeat(127),
    ]);
    input.finish();
    for (const text of ["x".repeat(128), "caf\u00e9", "a\u{10000}b", "\u007f"]) {
      const written = new Writer(1);
      written.str(text);
      const expected = new TextEncoder().encode(text);
      const read = new Reader(written.finish());
      expect(read.bytes()).toEqual(expected);
      read.finish();
    }
  } finally {
    encodeInto.mockRestore();
  }
});

test("a message only a broken binding writes is an invariant; a value no caller may store is invalid", () => {
  const invariant = expect.objectContaining({ code: "EMBEDDED_INVARIANT" });
  const invalid = expect.objectContaining({ code: "EMBEDDED_INVALID_ARGUMENT" });
  expect(() => new Reader(Uint8Array.of(0xff)).value()).toThrow(invariant);
  expect(() => new Writer().u32(-1)).toThrow(invariant);
  expect(() => new Writer().json(undefined)).toThrow(invariant);
  expect(() => encode(Symbol("value"))).toThrow(invalid);
});
