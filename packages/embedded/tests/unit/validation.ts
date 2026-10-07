import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { Value } from "../../src/runtime/value";
import { describe, expect, test } from "vitest";

import { validateJson } from "../../src/runtime/validate";
import { settings } from "../testkit/merge/history";
import { Editor, type EditorPort } from "../../src/merge/editor";

describe("convex value limits", () => {
  test("rejects reserved and empty field names", () => {
    expect(() => Value.check({ $x: 1 })).toThrow(/'\$'/);
    expect(() => Value.check({ "": 1 })).toThrow(/nonempty/);
  });

  test("rejects arrays longer than 8192 values", () => {
    expect(() => Value.check({ a: Array.from({ length: 8193 }, () => 0) })).toThrow(/8192/);
    expect(() => Value.check({ a: Array.from({ length: 8192 }, () => 0) })).not.toThrow();
  });

  test("rejects objects with more than 1024 fields", () => {
    const wide = Object.fromEntries(Array.from({ length: 1025 }, (_, i) => [`f${i}`, i]));
    expect(() => Value.check(wide)).toThrow(/1024/);
  });

  test("rejects values nested deeper than 16 levels", () => {
    let deep: unknown = 1;
    for (let i = 0; i < 18; i += 1) deep = { n: deep };
    expect(() => Value.check(deep)).toThrow(
      expect.objectContaining({ code: "EMBEDDED_INVALID_ARGUMENT" }),
    );
  });

  test("rejects strings with unpaired surrogates", () => {
    expect(() => Value.check({ s: "\uD800" })).toThrow(/Unicode/);
    expect(() => Value.check({ s: "ok" })).not.toThrow();
  });

  /**
   * Law: a string is admitted exactly when it pairs every surrogate, on every host: one without
   * `String.prototype.isWellFormed` (Hermes) refuses a lone surrogate as the deployment does.
   */
  test("a string is admitted exactly when its surrogates pair, whatever the host provides", () => {
    hegel.test((tc) => {
      const units = tc.draw(
        gs.arrays(gs.sampledFrom([0x61, 0xd800, 0xdbff, 0xdc00, 0xdfff, 0xd83d, 0xde00, 0xffff]), {
          maxSize: 8,
        }),
      );
      const text = String.fromCharCode(...units);
      const expected = text.isWellFormed();
      const native = Object.getOwnPropertyDescriptor(String.prototype, "isWellFormed");
      Reflect.deleteProperty(String.prototype, "isWellFormed");
      try {
        expect(Value.wellFormed(text)).toBe(expected);
        if (expected) expect(() => Value.check({ s: text })).not.toThrow();
        else expect(() => Value.check({ s: text })).toThrow(/Unicode/);
      } finally {
        if (native !== undefined) Object.defineProperty(String.prototype, "isWellFormed", native);
      }
    }, settings(200));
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
    expect(() => validateJson(undefined, { type: "string" }, "args.channel")).toThrow(
      "args.channel is required but absent",
    );
  });
});

describe("merge edit validation", () => {
  test("an edit a caller passes against a field it does not fit is an invalid argument", async () => {
    const invalid = expect.objectContaining({ code: "EMBEDDED_INVALID_ARGUMENT" });
    const port: EditorPort = {
      open: () =>
        Promise.resolve({
          group: new Uint8Array(24),
          scope: { lineage: new Uint8Array(32) },
        }),
      read: () => Promise.resolve(null as never),
    };
    await expect(new Editor("text", port).add({ delta: 1n })).rejects.toThrow(invalid);
    await expect(new Editor("count", port).retract({ value: "x" })).rejects.toThrow(invalid);
    await expect(new Editor("set", port).retract({ scalars: [] })).rejects.toThrow(invalid);
    const doc = new Editor("doc", port);
    const count = await doc.count();
    await expect(
      doc.text.insert({ target: count as never, at: { type: "end" }, text: "x" }),
    ).rejects.toThrow(invalid);
    await expect(doc.text.locate({ target: count as never, index: 0 })).rejects.toThrow(invalid);
  });
});
