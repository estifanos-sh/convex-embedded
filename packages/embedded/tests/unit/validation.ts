import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { commitTsPlaceholder } from "../../src/lib/commit";
import { Value } from "../../src/runtime/value";
import { compareValues, v, type Validator } from "convex/values";
import { describe, expect, test } from "vitest";

import { admitted, validateJson } from "../../src/runtime/validate";
import { settings } from "../testkit/merge/history";
import { json } from "../testkit/registered";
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

/** A value of each Convex type, and one no Convex type holds. */
const VALUES: ReadonlyArray<readonly [string, unknown]> = [
  ["string", "s"],
  ["string", "a|0123456789abcdef0123456789abcdef"],
  ["string", "b|0123456789abcdef0123456789abcdef"],
  ["number", 1.5],
  ["number", 2],
  ["bigint", 2n],
  ["boolean", true],
  ["null", null],
  ["bytes", new ArrayBuffer(2)],
  ["array", ["s", 2n]],
  ["object", { k: 1 }],
  ["commitTs", commitTsPlaceholder],
  ["none", () => 0],
];

/** The Convex types each scalar validator admits. */
const ADMITS: Record<string, readonly string[]> = {
  string: ["string"],
  number: ["number"],
  bigint: ["bigint"],
  boolean: ["boolean"],
  null: ["null"],
  bytes: ["bytes"],
  commitTs: ["bigint", "commitTs"],
  any: ["string", "number", "bigint", "boolean", "null", "bytes", "array", "object", "commitTs"],
};

const SCALARS: Record<string, Validator<unknown, "required", string>> = {
  string: v.string(),
  number: v.number(),
  bigint: v.int64(),
  boolean: v.boolean(),
  null: v.null(),
  bytes: v.bytes(),
  any: v.any(),
};

/** How a refusal names the value that arrived instead. */
function arrived(value: unknown): string {
  if (value === null) return "null";
  if (Array.isArray(value)) return "an array";
  if (value instanceof ArrayBuffer) return "bytes";
  return typeof value === "object" ? "an object" : `a ${typeof value}`;
}

const drawValue = gs.sampledFrom(VALUES);
const drawScalar = gs.sampledFrom(Object.keys(SCALARS));

function scalar(name: string): Validator<unknown, "required", string> {
  const validator = SCALARS[name];
  if (validator === undefined) throw new TypeError(name);
  return validator;
}

/**
 * Laws of Convex's argument and schema validators, as the device checks a value against one: each
 * law states which values a validator admits, and the device's refusal is an invalid argument
 * naming where the value failed. https://docs.convex.dev/functions/validation ("Object validators
 * don't allow extra properties") and https://docs.convex.dev/database/types (record keys "must be
 * only ASCII characters, nonempty, and not start with "$" or "_"", narrowed by `convex/values`'
 * `validateObjectField` to character codes 32 through 126).
 */
describe("validators admit what Convex's admit", () => {
  test("a scalar validator admits exactly the values of its type, and names what arrived", () => {
    hegel.test((tc) => {
      const path = tc.draw(gs.sampledFrom(["args.x", "value", "row.list[2]"]));
      for (const kind of Object.keys(ADMITS)) {
        const declared = kind === "commitTs" ? { type: "commitTs" as const } : json(scalar(kind));
        for (const [type, value] of VALUES) {
          const expected = ADMITS[kind]?.includes(type) === true;
          expect(admitted(value, declared)).toBe(expected);
          if (expected) {
            expect(() => validateJson(value, declared, path)).not.toThrow();
            continue;
          }
          let refusal: unknown;
          try {
            validateJson(value, declared, path);
          } catch (error) {
            refusal = error;
          }
          expect(refusal).toMatchObject({ code: "EMBEDDED_INVALID_ARGUMENT" });
          const message = refusal instanceof Error ? refusal.message : "";
          expect(message.startsWith(path)).toBe(true);
          if (kind !== "any") expect(message.endsWith(`; received ${arrived(value)}`)).toBe(true);
        }
      }
    }, settings(5));
  });

  test("an absent value is refused by every validator, as required but absent", () => {
    hegel.test((tc) => {
      const kind = tc.draw(drawScalar);
      expect(admitted(undefined, json(scalar(kind)))).toBe(false);
      expect(() => validateJson(undefined, json(scalar(kind)), "args.x")).toThrow(
        "args.x is required but absent",
      );
    }, settings(20));
  });

  test("an id validator admits exactly the ids of its own table", () => {
    hegel.test((tc) => {
      const table = tc.draw(gs.sampledFrom(["a", "b"]));
      const [type, value] = tc.draw(drawValue);
      const owned = typeof value === "string" && value.startsWith(`${table}|`);
      expect(admitted(value, json(v.id(table)))).toBe(owned);
      if (type !== "string") {
        expect(() => validateJson(value, json(v.id(table)), "id")).toThrow(
          `id must be an id; received ${arrived(value)}`,
        );
      }
    }, settings(100));
  });

  test("a literal validator admits exactly the values equal to it", () => {
    hegel.test((tc) => {
      const literal = tc.draw(gs.sampledFrom(["s", 1.5, 2, 2n, true, false]));
      const [, value] = tc.draw(drawValue);
      const equal = typeof value === typeof literal && compareValues(value as never, literal) === 0;
      expect(admitted(value, json(v.literal(literal)))).toBe(equal);
    }, settings(100));
  });

  test("an array validator admits an array exactly when it admits each of its elements", () => {
    hegel.test((tc) => {
      const element = scalar(tc.draw(drawScalar));
      const [, value] = tc.draw(drawValue);
      const entries = tc.draw(gs.arrays(drawValue, { maxSize: 4 })).map(([, entry]) => entry);
      const declared = json(v.array(element));
      expect(admitted(entries, declared)).toBe(
        entries.every((entry) => admitted(entry, json(element))),
      );
      if (!Array.isArray(value)) expect(admitted(value, declared)).toBe(false);
    }, settings(200));
  });

  test("a union validator admits exactly what one of its members admits", () => {
    hegel.test((tc) => {
      const members = tc
        .draw(gs.arrays(drawScalar, { minSize: 1, maxSize: 3 }))
        .map((name) => scalar(name));
      const [, value] = tc.draw(drawValue);
      const [first, ...rest] = members;
      if (first === undefined) return;
      expect(admitted(value, json(v.union(first, ...rest)))).toBe(
        members.some((member) => admitted(value, json(member))),
      );
    }, settings(200));
  });

  test("an object validator admits exactly its declared fields, each present or optional", () => {
    hegel.test((tc) => {
      const declared = tc.draw(
        gs.arrays(gs.tuples(drawScalar, gs.booleans()), { minSize: 3, maxSize: 3 }),
      );
      const names = ["a", "b", "c"];
      const fields = Object.fromEntries(
        declared.map(([kind, optional], index) => [
          names[index],
          optional ? v.optional(scalar(kind)) : scalar(kind),
        ]),
      );
      const value: Record<string, unknown> = {};
      for (const name of [...names, "z"]) {
        if (tc.draw(gs.booleans())) value[name] = tc.draw(drawValue)[1];
      }
      const expected =
        !("z" in value) &&
        declared.every(([kind, optional], index) => {
          const entry = value[names[index] ?? ""];
          return entry === undefined ? optional : admitted(entry, json(scalar(kind)));
        });
      expect(admitted(value, json(v.object(fields)))).toBe(expected);
      const [, other] = tc.draw(drawValue);
      if (Value.plain(other) === undefined || other === null) {
        expect(admitted(other, json(v.object(fields)))).toBe(false);
      }
    }, settings(300));
  });

  test("a record admits a key exactly when it is nonempty printable ASCII not starting $ or _", () => {
    hegel.test((tc) => {
      const codes = tc.draw(
        gs.arrays(gs.sampledFrom([0, 31, 32, 33, 36, 95, 97, 126, 127, 128, 233]), {
          maxSize: 3,
        }),
      );
      const key = String.fromCharCode(...codes);
      const valid =
        key.length > 0 &&
        !key.startsWith("$") &&
        !key.startsWith("_") &&
        codes.every((code) => code >= 32 && code <= 126);
      expect(admitted({ [key]: 1 }, json(v.record(v.string(), v.any())))).toBe(valid);
    }, settings(300));
  });

  test("a record admits an object exactly when its keys and its values validators admit each entry", () => {
    hegel.test((tc) => {
      const values = scalar(tc.draw(drawScalar));
      const keys = tc.draw(gs.sampledFrom([v.string(), v.id("a")]));
      const entries = tc.draw(
        gs.arrays(
          gs.tuples(gs.sampledFrom(["k", "m", "a|0123456789abcdef0123456789abcdef"]), drawValue),
          { maxSize: 4 },
        ),
      );
      const value = Object.fromEntries(entries.map(([key, [, entry]]) => [key, entry]));
      expect(admitted(value, json(v.record(keys, values)))).toBe(
        Object.entries(value).every(
          ([key, entry]) => admitted(key, json(keys)) && admitted(entry, json(values)),
        ),
      );
      expect(admitted(["s"], json(v.record(keys, values)))).toBe(false);
    }, settings(300));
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
