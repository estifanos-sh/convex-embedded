import { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/expo";

import { markStoreOpen } from "./perf";

const scope = globalThis as typeof globalThis & {
  __convexEmbeddedDemoClient?: ConvexEmbeddedClient;
};
const deploymentUrl = process.env.EXPO_PUBLIC_CONVEX_URL?.trim();
if (!deploymentUrl) {
  throw new Error(
    "Missing Convex deployment URL. Set EXPO_PUBLIC_CONVEX_URL in demos/expo/.env.local, or start the demo with `uv run tool demo`, and reload Metro.",
  );
}

export const client =
  scope.__convexEmbeddedDemoClient ??
  (scope.__convexEmbeddedDemoClient = new ConvexEmbeddedClient({
    path: "convex-embedded-demo.sqlite3",
    url: deploymentUrl,
  }));

export const clientReady = client.open().then(markStoreOpen);
