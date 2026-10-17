import path from "node:path";

import { withConvexEmbedded } from "@estifanos-sh/convex-embedded/metro";
import { getDefaultConfig } from "expo/metro-config.js";

import benchSchema from "../../../packages/embedded/bench/linear/convex/schema.ts";
import demoSchema from "../convex/schema.ts";

const projectRoot = import.meta.dirname;
const workspaceRoot = path.resolve(projectRoot, "../../..");
// The memory diagnostics' build (`node packages/embedded/bench/native/diagnose.ts`) bundles the
// bench's application under its own entry (`packages/embedded/bench/native/index.tsx`), so the
// device runs the bench's workloads.
const diagnostics = process.env.CONVEX_EMBEDDED_DIAGNOSTICS === "1";
const appDir = diagnostics
  ? path.resolve(workspaceRoot, "packages/embedded/bench/linear")
  : path.resolve(projectRoot, "..");
const convexDir = path.join(appDir, "convex");
const localDir = path.join(appDir, "local");
const libDir = path.resolve(projectRoot, "../lib");
const schema = diagnostics ? benchSchema : demoSchema;
const config = getDefaultConfig(projectRoot);

// Expo discovers pnpm workspace packages automatically, but the shared demo backend, its
// device-only sources and the demos' shared client code are not workspace packages. Add only those
// source roots and preserve Expo's resolver configuration.
config.watchFolders = [
  ...new Set([...(config.watchFolders ?? []), appDir, convexDir, localDir, libDir]),
];

// The diagnostics build bundles the package's own sources for its A/B harness, whose `declare`
// fields React Native's Babel preset refuses.
if (diagnostics)
  Object.assign(config.transformer, {
    babelTransformerPath: path.resolve(
      workspaceRoot,
      "packages/embedded/bench/native/transformer.ts",
    ),
  });

export default withConvexEmbedded(config, {
  convexDir,
  generatedPath: "embedded.generated.ts",
  local: localDir,
  root: workspaceRoot,
  schema,
});
