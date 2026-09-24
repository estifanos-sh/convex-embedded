import path from "node:path";

import { withConvexEmbedded } from "@estifanos-sh/convex-embedded/metro";
import { getDefaultConfig } from "expo/metro-config";

import schema from "../app/convex/schema";

const projectRoot = __dirname;
const workspaceRoot = path.resolve(projectRoot, "../..");
const convexDir = path.resolve(projectRoot, "../app/convex");
const localDir = path.resolve(projectRoot, "../app/local");
const config = getDefaultConfig(projectRoot);

// Expo discovers pnpm workspace packages automatically, but the shared demo backend and its
// device-only sources are not workspace packages. Add only those source roots and preserve Expo's
// resolver configuration.
config.watchFolders = [...new Set([...(config.watchFolders ?? []), convexDir, localDir])];

export default withConvexEmbedded(config, {
  convexDir,
  generatedPath: "embedded.generated.ts",
  local: localDir,
  root: workspaceRoot,
  schema,
});
