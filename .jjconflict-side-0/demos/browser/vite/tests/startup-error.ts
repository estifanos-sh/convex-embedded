import { expect, test } from "vitest";

import { isPageTeardownFailure, startupFailureGuidance } from "../src/startup-error";

test("gives stale browser artifacts rebuild and reload guidance", () => {
  expect(
    startupFailureGuidance(
      "storage artifact binding contract mismatch at browser WASM: expected current, got stale",
    ),
  ).toContain("Rebuild the browser WASM storage artifact");
  expect(
    startupFailureGuidance(
      "storage artifact binding contract mismatch at browser WASM: expected current, got stale",
    ),
  ).toContain("reload");
  expect(startupFailureGuidance("incompatible store: stale local layout")).toBeNull();
});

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
