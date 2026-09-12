import { expect, test } from "vitest";

import { isPageTeardownFailure } from "../src/startup-error";

test("only recognizes the worker error emitted during browser page teardown", () => {
  expect(
    isPageTeardownFailure(
      new Error("ConvexEmbeddedClient worker was terminated during page teardown."),
    ),
  ).toBe(true);
  expect(isPageTeardownFailure(new Error("worker was terminated during page teardown"))).toBe(
    false,
  );
  expect(isPageTeardownFailure(new Error("Convex Embedded failed to open"))).toBe(false);
  expect(
    isPageTeardownFailure("ConvexEmbeddedClient worker was terminated during page teardown."),
  ).toBe(false);
});
