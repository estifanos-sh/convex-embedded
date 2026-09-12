import { expect, test } from "vitest";

import { getTimerTime } from "../../src/lib/time";

test("loads the packaged WASM through the buffered fallback", async () => {
  const descriptor = Object.getOwnPropertyDescriptor(WebAssembly, "compileStreaming");
  Object.defineProperty(WebAssembly, "compileStreaming", {
    configurable: true,
    value: undefined,
  });
  localStorage.setItem(
    "convex-embedded.storageId",
    `browser-artifact-${getTimerTime()}-${Math.random().toString(36).slice(2)}`,
  );
  const { ConvexEmbeddedClient } = await import("@estifanos-sh/convex-embedded/browser");
  const client = new ConvexEmbeddedClient();
  try {
    await client.open();
    expect(client.connectionState().local).toMatchObject({ status: "ready" });
  } finally {
    await client.close();
    if (descriptor === undefined)
      delete (WebAssembly as { compileStreaming?: unknown }).compileStreaming;
    else Object.defineProperty(WebAssembly, "compileStreaming", descriptor);
  }
});
