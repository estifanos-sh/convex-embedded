import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";

import { WasmArtifact } from "../../src/browser/artifact";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import { CURRENT_STORAGE_BINDING_CONTRACT_ID } from "../../src/storage/contract";

const state = vi.hoisted(() => ({ exports: {} as Record<string, unknown> }));

// The instantiated program is the only thing faked: what `WasmArtifact.open` does with the
// exports it answers is the product path.
vi.mock("@napi-rs/wasm-runtime", () => ({
  getDefaultContext: () => ({}),
  instantiateNapiModule: async () => ({ napiModule: { exports: state.exports } }),
  WASI: class {},
}));

const addon = {
  bindingContractId: () => CURRENT_STORAGE_BINDING_CONTRACT_ID,
  contractId: () => CURRENT_WIRE_CONTRACT_ID,
  Store: { open: () => undefined },
};

const source = {
  wasm: new URL("https://artifact.test/index.wasm"),
  memory: new URL("https://artifact.test/memory.json"),
};

describe("browser WASM artifact validation", () => {
  beforeEach(() => {
    vi.stubGlobal("crossOriginIsolated", true);
    vi.stubGlobal("fetch", async (url: URL) =>
      String(url).endsWith(".json")
        ? Response.json({ initialMemoryPages: 1, files: ["", "-wal", "-shm"] })
        : new Response(new Uint8Array([0])),
    );
  });

  afterEach(() => {
    vi.unstubAllGlobals();
  });

  test("accepts an artifact speaking both compiled-in contracts", async () => {
    state.exports = addon;
    const artifact = await WasmArtifact.open(source);
    expect(artifact.module).toBe(addon);
    artifact.pthreads.close();
  });

  test("refuses an artifact under a rotated binding contract", async () => {
    state.exports = { ...addon, bindingContractId: () => "sha256:rotated" };
    await expect(WasmArtifact.open(source)).rejects.toThrow("binding contract mismatch");
  });

  test("refuses an artifact under a rotated wire contract", async () => {
    state.exports = { ...addon, contractId: () => "sha256:rotated" };
    await expect(WasmArtifact.open(source)).rejects.toThrow("wire contract mismatch");
  });
});
