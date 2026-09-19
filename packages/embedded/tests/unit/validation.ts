import { describe, expect, test } from "vitest";

import { check } from "../../src/runtime/codec";
import { validateJson, validateValue } from "../../src/runtime/validate";

describe("convex value limits", () => {
  test("rejects reserved and empty field names", () => {
    expect(() => check({ $x: 1 })).toThrow(/'\$'/);
    expect(() => check({ "": 1 })).toThrow(/nonempty/);
  });

  test("rejects arrays longer than 8192 values", () => {
    expect(() => check({ a: Array.from({ length: 8193 }, () => 0) })).toThrow(/8192/);
    expect(() => check({ a: Array.from({ length: 8192 }, () => 0) })).not.toThrow();
  });

  test("rejects objects with more than 1024 fields", () => {
    const wide = Object.fromEntries(Array.from({ length: 1025 }, (_, i) => [`f${i}`, i]));
    expect(() => check(wide)).toThrow(/1024/);
  });

  test("rejects values nested deeper than 16 levels", () => {
    let deep: unknown = 1;
    for (let i = 0; i < 18; i += 1) deep = { n: deep };
    expect(() => check(deep)).toThrow(/nests deeper/);
  });

  test("rejects strings with unpaired surrogates", () => {
    expect(() => check({ s: "\uD800" })).toThrow(/Unicode/);
    expect(() => check({ s: "ok" })).not.toThrow();
  });
});

describe("validator failure messages", () => {
  const document = {
    type: "object",
    value: {
      body: { fieldType: { type: "string" }, optional: false },
      title: { fieldType: { type: "string" }, optional: true },
    },
  } as const;

  test("reports an absent required field as absent, not as a type mismatch", () => {
    expect(() => validateJson({ title: "note" }, document as never, "documents")).toThrow(
      "documents.body is required but absent",
    );
  });

  test("reports a mistyped field with the type that arrived", () => {
    expect(() => validateJson({ body: 7 }, document as never, "documents")).toThrow(
      "documents.body must be a string; received a number",
    );
  });

  test("separates an absent field from an explicit null", () => {
    expect(() => validateJson({ body: null }, document as never, "documents")).toThrow(
      "documents.body must be a string; received null",
    );
  });

  test("an optional field stays absent-tolerant", () => {
    expect(() => validateJson({ body: "text" }, document as never, "documents")).not.toThrow();
  });

  test("the runtime validator form reports absence the same way", () => {
    expect(() => validateValue(undefined, { kind: "string" } as never, "args.channel")).toThrow(
      "args.channel is required but absent",
    );
  });
});
