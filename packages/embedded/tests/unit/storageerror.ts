import { describe, expect, test } from "vitest";

import { WasmStore } from "../../src/browser/store";
import { EmbeddedError } from "../../src/lib/error";
import { NativeStore } from "../../src/storage/native";
import { Setup } from "../../src/storage/setup";
import { Store } from "../../src/storage/store";
import { FakeBinding } from "../testkit/fake/binding";

const foreignLayout = new Error(
  "[convex-embedded:EMBEDDED_STORE_INCOMPATIBLE] active contract does not match the current exact physical layout; the store was preserved",
);

describe("storage open error boundaries", () => {
  test.each([
    ["Node", () => NativeStore.open({ open: () => Promise.reject(foreignLayout) }, "test")],
    ["browser", () => WasmStore.open({ open: () => Promise.reject(foreignLayout) }, "test")],
  ])("%s keeps a store of another layout typed as incompatible", async (_name, open) => {
    const error = await open().then(
      () => undefined,
      (cause: unknown) => cause,
    );
    expect(error).toBeInstanceOf(EmbeddedError);
    expect(error).toHaveProperty("code", "EMBEDDED_STORE_INCOMPATIBLE");
  });

  test("normalizes an incompatible-layout failure raised by migration prepare after open", async () => {
    const store = new Store(
      new NativeStore(
        new FakeBinding({ migration: () => ({ prepare: () => Promise.reject(foreignLayout) }) }),
      ),
    );
    const error = await new Setup(store, {
      runner: async () => undefined,
      remote: false,
      schema: { hash: "f".repeat(64), setupHash: "", tables: [] },
    })
      .open()
      .then(
        () => undefined,
        (cause: unknown) => cause,
      );
    expect(error).toBeInstanceOf(EmbeddedError);
    expect(error).toHaveProperty("code", "EMBEDDED_STORE_INCOMPATIBLE");
  });
});
