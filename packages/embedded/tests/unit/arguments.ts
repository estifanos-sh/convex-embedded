import { expect, test } from "vitest";

import { defineLocal } from "../../src/local/internal";
import { Value } from "../../src/runtime/value";
import { defineEmbeddedSchema } from "../../src/schema/define";

const code = (value: string) => expect.objectContaining({ code: value });

test("a value Convex cannot store is refused as an invalid argument", () => {
  expect(() => Value.check({ $reserved: 1 })).toThrow(code("EMBEDDED_INVALID_ARGUMENT"));
  expect(() => Value.check({ big: 2n ** 64n })).toThrow(code("EMBEDDED_INVALID_ARGUMENT"));
});

test("a local module defined over anything but an embedded schema is a definition error", () => {
  const copy = structuredClone(defineEmbeddedSchema({}));
  expect(() => defineLocal(copy)).toThrow(code("EMBEDDED_DEFINITION"));
});
