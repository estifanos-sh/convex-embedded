import { expect, test } from "vitest";

import { EmbeddedError } from "../../src/lib/error";
import { deserializeError, serializeError } from "../../src/browser/protocol";

test("preserves typed embedded codes across the browser worker boundary", () => {
  const source = new EmbeddedError(
    "EMBEDDED_STORAGE",
    "[convex-embedded:EMBEDDED_STORAGE] preserved",
  );
  const roundtrip = deserializeError(serializeError(source));
  expect(roundtrip).toBeInstanceOf(EmbeddedError);
  expect(roundtrip).toMatchObject({ code: "EMBEDDED_STORAGE", message: source.message });
});
