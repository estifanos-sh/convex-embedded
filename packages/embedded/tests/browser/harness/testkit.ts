import type { WasmSource } from "../../../src/browser/artifact";

import threadWorkerUrl from "../../../dist/thread/browser-worker.mjs?url";
import memoryUrl from "../../../dist/wasm-testkit/memory.json?url";
import wasmUrl from "../../../dist/wasm-testkit/index.wasm?url";

declare const Worker: new (
  url: URL | string,
  options: { name?: string; type: "module" },
) => {
  addEventListener(type: "message", callback: (event: unknown) => void): void;
  addEventListener(type: "error", callback: (event: unknown) => void): void;
  postMessage(message: unknown): void;
  removeEventListener(type: "message", callback: (event: unknown) => void): void;
};

/** The `--testkit` artifact: the shipped store plus the counting allocator and `heap_read`. */
export function testkitWasm(): WasmSource {
  return {
    wasm: new URL(wasmUrl, import.meta.url),
    memory: new URL(memoryUrl, import.meta.url),
    worker: () => new Worker(new URL(threadWorkerUrl, import.meta.url), { type: "module" }),
  };
}
