import { describe, expect, test } from "vitest";

import { isPageCursor, pageCursorBoundary } from "../../src/runtime/query";

describe("page cursors", () => {
  test("accepts structural cursor payloads and ignores ordinary strings", () => {
    const cursor = btoa(JSON.stringify({ f: ["_id"], k: ["id"], u: [] }))
      .replaceAll("+", "-")
      .replaceAll("/", "_")
      .replaceAll("=", "");
    expect(isPageCursor(cursor)).toBe(true);
    expect(isPageCursor("ordinary argument")).toBe(false);
    expect(isPageCursor("not-base64")).toBe(false);
    expect(pageCursorBoundary(cursor)?.rowId).toBe("id");
  });

  test("recognizes the opaque end payload", () => {
    expect(isPageCursor("eyJlIjp0cnVlfQ")).toBe(true);
    expect(pageCursorBoundary("eyJlIjp0cnVlfQ")).toBeUndefined();
  });
});
