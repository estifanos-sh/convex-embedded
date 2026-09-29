import { expect, test } from "vitest";

import { Plan } from "../../../src/merge/plan";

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
