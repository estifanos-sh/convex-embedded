import { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/native";
import { Platform } from "react-native";

import { markStoreOpen } from "./perf";

const scope = globalThis as typeof globalThis & {
  __convexEmbeddedDemoClient?: ConvexEmbeddedClient;
};
const configured = process.env.EXPO_PUBLIC_CONVEX_URL?.trim();
if (!configured) {
  throw new Error(
    "Missing Convex deployment URL. Set VITE_CONVEX_URL in the repository's .env.local, and reload Metro.",
  );
}
const deploymentUrl =
  Platform.OS === "android"
    ? configured.replace(/^(https?:\/\/)(127\.0\.0\.1|localhost)(?=[:/]|$)/, "$110.0.2.2")
    : configured;

export const client =
  scope.__convexEmbeddedDemoClient ??
  (scope.__convexEmbeddedDemoClient = new ConvexEmbeddedClient(deploymentUrl, {
    path: "embedded-demo.store",
  }));

void client.open().then(markStoreOpen, () => undefined);
