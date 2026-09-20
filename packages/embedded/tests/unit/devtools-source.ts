import { describe, expect, test, vi } from "vitest";

import { createEmbeddedDevtoolsSource } from "../../src/devtools/core/source";
import { runtimeFailureRecovery } from "../../src/devtools/core/runtime-failure";
import { time } from "../../src/devtools/ui/dom";
import { createDevtoolsBridge, type DevtoolsClientSnapshot } from "../../src/runtime/bridge";
import type { EmbeddedClient } from "../../src/runtime/client";

const emptyClient = (): DevtoolsClientSnapshot => ({
  closed: false,
  operations: [],
  queries: [],
  runnerId: "runner",
  uploads: [],
});

test("formats monotonic event time without treating it as Unix epoch time", () => {
  expect(time(65_432)).toBe("T+1:05.432");
  expect(time(undefined)).toBe("");
});

describe("devtools runtime recovery", () => {
  test("classifies stale storage artifacts separately from recoverable local data", () => {
    const artifact = runtimeFailureRecovery(
      "storage artifact binding contract mismatch at wasm: expected current, got stale",
    );
    expect(artifact).toMatchObject({
      kind: "artifact-contract",
      retry: false,
      reset: false,
    });
    expect(artifact.summary).toContain("Rebuild or reinstall the browser WASM storage artifact");
    expect(artifact.summary).toContain("reload");

    expect(runtimeFailureRecovery("incompatible store: physical layout changed")).toMatchObject({
      kind: "local-data",
      retry: true,
      reset: true,
    });
    for (const message of [
      "turso: Corrupt database page",
      "turso: I/O error: short read on page 1: expected 512 bytes, got 1",
    ]) {
      expect(runtimeFailureRecovery(message)).toMatchObject({
        kind: "local-data",
        retry: true,
        reset: true,
      });
    }
  });

  test("does not offer a local-store reset for an artifact contract mismatch", async () => {
    const client = {} as EmbeddedClient;
    const resetLocalStore = vi.fn(async () => undefined);
    createDevtoolsBridge(client, {
      canResetLocalStore: () => true,
      clearActivity: () => undefined,
      resetLocalStore,
      runFunction: async () => undefined,
      runtime: async () => {
        throw new Error(
          "storage artifact binding contract mismatch at wasm: expected new, got old",
        );
      },
      snapshot: emptyClient,
    });
    const source = createEmbeddedDevtoolsSource(client);
    try {
      await source.refresh();
      expect(source.getSnapshot("data").runtime.status).toBe("error");
      expect(source.canResetFailedLocalStore()).toBe(false);
      await expect(source.resetFailedLocalStore()).rejects.toThrow(
        "only after a recoverable local-store failure",
      );
      expect(resetLocalStore).not.toHaveBeenCalled();
    } finally {
      source.dispose();
    }
  });
});
