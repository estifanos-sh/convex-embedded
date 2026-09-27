import { expect, test } from "vitest";

import { parseObject, stringify } from "../../src/devtools/ui/json";

test("the document editor round-trips bigint and bytes fields through Convex JSON", () => {
  const fields = {
    count: 12n,
    payload: new Uint8Array([1, 2, 255]).buffer,
    nested: { when: 1.5, tags: ["a"], flag: null },
  };
  const text = stringify(fields);
  expect(text).toContain('"$integer"');
  expect(text).toContain('"$bytes"');
  expect(parseObject(text)).toEqual(fields);
  expect(stringify({ count: 12n }, 0)).toBe('{"count":{"$integer":"DAAAAAAAAAA="}}');
});

test("the document editor refuses anything but an object", () => {
  expect(() => parseObject("[1]")).toThrow(
    expect.objectContaining({ code: "EMBEDDED_INVALID_ARGUMENT" }),
  );
  expect(() => parseObject("{")).toThrow();
});
