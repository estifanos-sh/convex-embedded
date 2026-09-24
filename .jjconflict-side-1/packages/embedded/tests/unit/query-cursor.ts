import { describe, expect, test } from "vitest";

import { PageCursor } from "../../src/runtime/query";

describe("page cursors", () => {
  test("accepts structural cursor payloads and ignores ordinary strings", () => {
    const cursor = btoa(JSON.stringify({ f: ["_id"], k: ["id"], u: [] }))
      .replaceAll("+", "-")
      .replaceAll("/", "_")
      .replaceAll("=", "");
    expect(PageCursor.decode(cursor)?.text).toBe(cursor);
    expect(PageCursor.decode("ordinary argument")).toBeUndefined();
    expect(PageCursor.decode("not-base64")).toBeUndefined();
    expect(PageCursor.decode(cursor)?.boundary?.rowId).toBe("id");
  });

  test("recognizes the opaque end payload", () => {
    expect(PageCursor.decode("eyJlIjp0cnVlfQ")?.text).toBe("eyJlIjp0cnVlfQ");
    expect(PageCursor.decode("eyJlIjp0cnVlfQ")?.boundary).toBeUndefined();
  });
});
