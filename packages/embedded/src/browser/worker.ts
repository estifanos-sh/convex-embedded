import { instantiateNapiModuleSync, MessageHandler, WASI } from "@napi-rs/wasm-runtime";

import { OpfsDirectory } from "./opfs";

const handler = new MessageHandler({
  onLoad({ wasmMemory, wasmModule }: { wasmMemory: unknown; wasmModule: unknown }) {
    const wasi = new WASI({
      print: (...args: unknown[]) => console.log(...args),
      printErr: (...args: unknown[]) => console.error(...args),
    });
    return instantiateNapiModuleSync(wasmModule, {
      childThread: true,
      wasi,
      overwriteImports(importObject: {
        emnapi?: object;
        env?: Record<string, unknown>;
        napi?: object;
      }) {
        importObject.env = {
          ...importObject.env,
          ...importObject.napi,
          ...importObject.emnapi,
          ...OpfsDirectory.stub(),
          memory: wasmMemory,
        };
      },
    });
  },
});

declare const self: { onmessage: ((event: unknown) => void) | null };

self.onmessage = (event) => handler.handle(event);
