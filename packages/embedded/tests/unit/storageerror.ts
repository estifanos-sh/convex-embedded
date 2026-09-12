import { describe, expect, test } from "vitest";

import { WasmStore } from "../../src/browser/store";
import { isEmbeddedError } from "../../src/lib/error";
import { openArtifactStore } from "../../src/storage/artifact";
import { StoreAdapter, type StoreBinding } from "../../src/storage/binding";

const foreignLayout = new Error(
  "[convex-embedded:EMBEDDED_STORAGE] active contract does not match the current exact physical layout; the store was preserved",
);

describe("storage open error boundaries", () => {
  test.each([
    ["Node", () => openArtifactStore({ open: () => Promise.reject(foreignLayout) }, "test")],
    ["browser", () => WasmStore.openWith({ open: () => Promise.reject(foreignLayout) }, "test")],
  ])("%s preserves the typed storage classification", async (_name, open) => {
    const error = await open().then(
      () => undefined,
      (cause: unknown) => cause,
    );
    expect(isEmbeddedError(error, "EMBEDDED_STORAGE")).toBe(true);
  });

  test("normalizes an incompatible-layout failure raised by migrationPrepare after open", async () => {
    const store = new StoreAdapter({
      migrationPrepare: () => Promise.reject(foreignLayout),
    } as unknown as StoreBinding);
    const error = await store.candidate
      .prepare({ hash: "f".repeat(64), setupHash: "", tables: [] })
      .then(
        () => undefined,
        (cause: unknown) => cause,
      );
    expect(isEmbeddedError(error, "EMBEDDED_STORAGE")).toBe(true);
  });
});
