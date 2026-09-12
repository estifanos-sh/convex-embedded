import type { WasmSource } from "../../../src/browser/artifact";
import type { StoreSchema } from "../../../src/storage/types";

import napiWorkerUrl from "../../../dist/thread/browser-worker.mjs?url";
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
  const response = await fetch(wasmUrl);
  if (!response.ok) throw new Error(`failed to load packaged WASM artifact: ${response.status}`);
  return {
    modules,
    storeSchema: embeddedSchema.runtimeStoreSchema,
    wasm: {
      bytes: await response.arrayBuffer(),
      worker: () => new Worker(new URL(napiWorkerUrl, import.meta.url), { type: "module" }),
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
