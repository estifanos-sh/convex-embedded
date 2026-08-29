import { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/browser";

declare const __CONVEX_EMBEDDED_CONVEX_URL__: string;

declare global {
  var __convexEmbeddedDemoClient: ConvexEmbeddedClient | undefined;
}

// The demo is unreleased: protocol changes select a fresh store instead of replaying stale work.
const DEMO_STORAGE_ID = "document-demo-p22";
const remoteUrl = __CONVEX_EMBEDDED_CONVEX_URL__.trim();
if (!remoteUrl) {
  throw new Error(
    "Missing Convex deployment URL. Set VITE_CONVEX_URL in the repository root .env.local.",
  );
}
try {
  if (globalThis.localStorage?.getItem("convex-embedded.storageId") !== DEMO_STORAGE_ID) {
    globalThis.localStorage?.setItem("convex-embedded.storageId", DEMO_STORAGE_ID);
  }
} catch {
  // Demo storage identity is a development convenience. If localStorage is unavailable,
  // the browser package falls back to its normal default.
}

export const client =
  globalThis.__convexEmbeddedDemoClient ??
  (globalThis.__convexEmbeddedDemoClient = new ConvexEmbeddedClient({ url: remoteUrl }));

/** Await before rendering consumers that issue queries. */
export const clientReady = client.open();
