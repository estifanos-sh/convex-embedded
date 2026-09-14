import { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/browser";

declare const __CONVEX_EMBEDDED_CONVEX_URL__: string;

declare global {
  var __convexEmbeddedDemoClient: ConvexEmbeddedClient | undefined;
}

const remoteUrl = __CONVEX_EMBEDDED_CONVEX_URL__.trim();
if (!remoteUrl) {
  throw new Error(
    "Missing Convex deployment URL. Set VITE_CONVEX_URL in the repository root .env.local.",
  );
}
export const client =
  globalThis.__convexEmbeddedDemoClient ??
  (globalThis.__convexEmbeddedDemoClient = new ConvexEmbeddedClient({ url: remoteUrl }));

export const clientReady = client.open();

if (import.meta.hot) {
  import.meta.hot.dispose(() => {
    if (globalThis.__convexEmbeddedDemoClient === client) {
      globalThis.__convexEmbeddedDemoClient = undefined;
    }
    void client.close();
  });
}
