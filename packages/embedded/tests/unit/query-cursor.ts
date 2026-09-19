import { describe, expect, test } from "vitest";

import { pageCursor, pageCursorBoundary } from "../../src/runtime/query";

describe("page cursors", () => {
  test("accepts structural cursor payloads and ignores ordinary strings", () => {
    const cursor = btoa(JSON.stringify({ f: ["_id"], k: ["id"], u: [] }))
      .replaceAll("+", "-")
      .replaceAll("/", "_")
      .replaceAll("=", "");
    expect(pageCursor(cursor)).toBe(cursor);
    expect(pageCursor("ordinary argument")).toBeUndefined();
    expect(pageCursor("not-base64")).toBeUndefined();
    expect(pageCursorBoundary(cursor)?.rowId).toBe("id");
  });

  test("recognizes the opaque end payload", () => {
    expect(pageCursor("eyJlIjp0cnVlfQ")).toBe("eyJlIjp0cnVlfQ");
    expect(pageCursorBoundary("eyJlIjp0cnVlfQ")).toBeUndefined();
  });
});
