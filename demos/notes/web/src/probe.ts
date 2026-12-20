import { client } from "./lib/client";

/**
 * What a browser test lane needs of the client in a development build, and nothing an
 * application would write: it reads connection state and settlements off
 * `__convexEmbeddedDemoClient`.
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
