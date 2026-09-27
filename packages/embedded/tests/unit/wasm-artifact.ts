import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";

import { WasmArtifact } from "../../src/browser/artifact";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import { CURRENT_STORAGE_BINDING_CONTRACT_ID } from "../../src/storage/contract";
import { Writer } from "../../src/storage/writer";

const source = {
  wasm: new URL("https://artifact.test/index.wasm"),
  memory: new URL("https://artifact.test/memory.json"),
};

/**
 * The instantiated module is the only thing faked: its exports leave each contract id as a reply
 * block in linear memory, and what `WasmArtifact.open` does with them is the product path.
 */
function program(ids: { binding: string; wire: string }) {
  const memory = new WebAssembly.Memory({ initial: 1, maximum: 1, shared: true });
  let end = 8;
  const leave = (id: string) => {
    const out = new Writer();
    out.byte(0);
    out.str(id);
    const reply = out.finish();
    const block = end;
    new DataView(memory.buffer).setUint32(block, reply.length, true);
    new Uint8Array(memory.buffer).set(reply, block + 4);
    end += 4 + reply.length;
    return block;
  };
  const exports: Record<string, () => number> = {
    binding_contract_id: () => leave(ids.binding),
    contract_id: () => leave(ids.wire),
  };
  for (const name of [
    "store_open",
    "store_call",
    "store_close",
    "remote_run",
    "transport_frame",
    "transport_closed",
    "transport_wake",
    "host_next",
    "host_reply",
    "job_run",
    "binding_alloc",
    "binding_release",
    "_initialize",
  ]) {
    exports[name] = () => 0;
  }
  return { exports, memory };
}

function stub(fake: ReturnType<typeof program>): void {
  vi.stubGlobal("WebAssembly", {
    ...WebAssembly,
    Memory: class {
      readonly buffer = fake.memory.buffer;
    },
    compileStreaming: undefined,
    compile: async () => ({}),
    instantiate: async () => ({ exports: fake.exports }),
  });
}

const contracts = { binding: CURRENT_STORAGE_BINDING_CONTRACT_ID, wire: CURRENT_WIRE_CONTRACT_ID };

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
    stub(program(contracts));
    const artifact = await WasmArtifact.open(source);
    expect(artifact.module.bindingContractId()).toBe(CURRENT_STORAGE_BINDING_CONTRACT_ID);
    expect(artifact.module.contractId()).toBe(CURRENT_WIRE_CONTRACT_ID);
    artifact.pthreads.close();
  });

  test("refuses an artifact under a rotated binding contract", async () => {
    stub(program({ ...contracts, binding: "sha256:rotated" }));
    await expect(WasmArtifact.open(source)).rejects.toThrow("binding contract mismatch");
  });

  test("refuses an artifact under a rotated wire contract", async () => {
    stub(program({ ...contracts, wire: "sha256:rotated" }));
    await expect(WasmArtifact.open(source)).rejects.toThrow("wire contract mismatch");
  });

  test("refuses an artifact missing a call export", async () => {
    const fake = program(contracts);
    delete fake.exports.store_call;
    stub(fake);
    await expect(WasmArtifact.open(source)).rejects.toThrow(
      expect.objectContaining({ code: "EMBEDDED_RUNTIME" }),
    );
  });
});
