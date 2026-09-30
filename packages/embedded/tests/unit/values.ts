import { v } from "convex/values";
import { describe, expect, test } from "vitest";

import { fieldMeta } from "../../src/schema/meta";
import { e } from "../../src/schema/values";

function json(value: unknown) {
  return (value as { json: unknown }).json;
}

describe("embedded values", () => {
  test("named merge validators remain normal Convex validators", () => {
    expect(json(e.text())).toEqual(json(v.string()));
    expect(json(e.count())).toEqual(json(v.number()));
    expect(json(e.doc(v.object({ blocks: v.array(v.any()) })))).toEqual(
      json(v.object({ blocks: v.array(v.any()) })),
    );
    expect(json(e.set(v.string()))).toEqual(json(v.array(v.string())));
  });

  test("named validators carry private runtime metadata", () => {
    const body = e.text();
    const votes = e.count();
    const document = e.doc(v.object({ blocks: v.array(v.any()) }));
    const tags = e.set(v.string());

    expect(fieldMeta.decode(body)).toEqual({
      merge: { kind: "text" },
    });
    expect(fieldMeta.decode(votes)).toEqual({
      merge: { kind: "count" },
    });
    expect(fieldMeta.decode(document)).toEqual({
      merge: {
        kind: "doc",
        shape: expect.objectContaining({ kind: "map" }),
        projection: {
          type: "object",
          value: {
            blocks: { fieldType: { type: "array", value: { type: "any" } }, optional: false },
          },
        },
      },
    });
    expect(fieldMeta.decode(tags)).toEqual({
      merge: { kind: "set", member: { type: "string" } },
    });
    expect(fieldMeta.decode(v.string())).toBeUndefined();
  });

  test("annotations cannot be combined", () => {
    expect(() => e.doc(e.set(v.string()))).toThrow(
      expect.objectContaining({ code: "EMBEDDED_DEFINITION" }),
    );
  });
});
