import { client } from "./lib/client";

/**
 * What the browser test lane needs of the client in a development build, and nothing an
 * application would write: the lane reads connection state and settlements off
 * `__convexEmbeddedDemoClient` (`packages/embedded/bench/tabs/app.ts`).
 */
declare global {
  var __convexEmbeddedDemoClient: typeof client | undefined;
}

globalThis.__convexEmbeddedDemoClient = client;

if (import.meta.hot)
  import.meta.hot.dispose(() => {
    if (globalThis.__convexEmbeddedDemoClient === client)
      globalThis.__convexEmbeddedDemoClient = undefined;
  });
