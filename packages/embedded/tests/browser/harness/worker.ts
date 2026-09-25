import type { WasmSource } from "../../../src/browser/artifact";
import type { StoreSchema } from "../../../src/storage/types";

import threadWorkerUrl from "../../../dist/thread/browser-worker.mjs?url";
import memoryUrl from "../../../dist/wasm/memory.json?url";
import wasmUrl from "../../../dist/wasm/index.wasm?url";

declare const Worker: new (
  url: URL | string,
  options: { name?: string; type: "module" },
) => {
  addEventListener(type: "message", callback: (event: unknown) => void): void;
  addEventListener(type: "error", callback: (event: unknown) => void): void;
  postMessage(message: unknown): void;
  removeEventListener(type: "message", callback: (event: unknown) => void): void;
};

export async function loadWorkerFixture(): Promise<{
  modules: Awaited<typeof import("virtual:convex-embedded")>["modules"];
  storeSchema: StoreSchema;
  wasm: WasmSource;
}> {
  const { embeddedSchema, modules } = await import("virtual:convex-embedded");
  return {
    modules,
    storeSchema: embeddedSchema.runtimeStoreSchema,
    wasm: {
      wasm: new URL(wasmUrl, import.meta.url),
      memory: new URL(memoryUrl, import.meta.url),
      worker: () => new Worker(new URL(threadWorkerUrl, import.meta.url), { type: "module" }),
    },
  };
}

export function replyToWorkerRequest(result: Promise<unknown>): void {
  void result
    .then((value) => self.postMessage({ ok: true, result: value }))
    .catch((error: unknown) =>
      self.postMessage({
        error: error instanceof Error ? `${error.name}: ${error.message}` : String(error),
        ok: false,
      }),
    );
}
