import { expect, test, vi } from "vitest";

import { Plan } from "../../../src/merge/plan";
import { Field } from "../../../src/runtime/field";
import type { NativeMerge } from "../../../src/storage/native";
import { surface } from "../../testkit/native";

test("plan symbols are private until execute resolves the returned result", async () => {
  const author = vi.fn<NativeMerge["fieldAuthor"]>();
  const field = await Field.open<unknown, "map">(
    surface({
      fieldAuthor: author,
      fieldRead: async () => "null",
      manifestRead: async () => ({ epoch: 1, version: 1 }),
    }),
    { table: "documents", rowId: "documents:1", field: "body", kind: "doc" },
    async () => undefined,
  );
  author.mockResolvedValue({
    groupId: { bytes: Uint8Array.of(4), key: "token-4" },
    result: JSON.stringify({ id: { bytes: [5], key: "token-5" } }),
    update: Uint8Array.of(0),
  });
  let symbol: unknown;

  const result = await field.author((group) => {
    const assigned = group.map.assign({ target: group.root, key: "title", value: "Draft" });
    symbol = assigned;
    expect(assigned).not.toHaveProperty("bytes");
    expect(assigned).not.toHaveProperty("key");
    return { id: assigned };
  });

  expect(result.result.id).toEqual({ bytes: Uint8Array.of(5).buffer, key: "token-5" });
  expect(result.result.id).not.toBe(symbol);
});

test("symbols cannot cross plan callbacks and Unicode text uses scalar offsets", () => {
  const first = new Plan<"map">("map");
  const text = first.group.text();
  const second = new Plan<"map">("map");

  expect(() =>
    second.group.map.assign({ target: second.group.root, key: "body", value: text }),
  ).toThrow(expect.objectContaining({ code: "EMBEDDED_INVALID_ARGUMENT" }));
  const unicode = new Plan<"text">("text");
  expect(
    unicode.group.text.insert({ target: unicode.group.root, at: { type: "start" }, text: "A🧪" })
      .scalarCount,
  ).toBe(2);
});
