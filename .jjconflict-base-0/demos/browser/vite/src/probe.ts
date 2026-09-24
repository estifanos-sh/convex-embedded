import { client } from "./lib/client";

/**
 * What the browser test lane and hot reload need of the client, and nothing an application
 * would write: the lane reads connection state and settlements off `__convexEmbeddedDemoClient`,
 * and a hot reload of the client module closes the client it replaces, which owns the storage
 * worker.
 */
declare global {
  var __convexEmbeddedDemoClient: typeof client | undefined;
}

globalThis.__convexEmbeddedDemoClient = client;

if (import.meta.hot) {
  import.meta.hot.dispose(() => {
    if (globalThis.__convexEmbeddedDemoClient === client) {
      globalThis.__convexEmbeddedDemoClient = undefined;
    }
    void client.close();
  });
}
