const fs = require("node:fs");
const path = require("node:path");
const { parseEnv } = require("node:util");

const { withConvexEmbedded } = require("@estifanos-sh/convex-embedded/metro");
const { getDefaultConfig } = require("expo/metro-config");

const workspaceRoot = path.resolve(__dirname, "../../..");
// Every notes demo (web, Swift, Kotlin, React Native) reads its deployment from the root
// `.env.local`, so all of them sync through one backend.
const rootEnv = path.join(workspaceRoot, ".env.local");
const env = fs.existsSync(rootEnv) ? parseEnv(fs.readFileSync(rootEnv, "utf8")) : {};
if (env.VITE_CONVEX_URL) process.env.EXPO_PUBLIC_CONVEX_URL ??= env.VITE_CONVEX_URL;
// The web app's public origin, whose `/join` an invite link names (`src/client.ts`).
if (env.NOTES_URL) process.env.EXPO_PUBLIC_NOTES_URL ??= env.NOTES_URL;
if (env.VITE_CONVEX_SITE_URL) process.env.EXPO_PUBLIC_CONVEX_SITE_URL ??= env.VITE_CONVEX_SITE_URL;
// The drill harness ships only in a bench build, which the p2p harness asks for with
// `EXPO_PUBLIC_DRILL=1`; defined empty otherwise, so Metro folds `src/client.ts`'s guard and drops
// `src/drill.ts` from the bundle.
process.env.EXPO_PUBLIC_DRILL ??= "";
// The schema seals a private space's content, so its device pack is signed
// (docs/spec/fields/sealed.yaml, Signed): the key is a build secret, a PEM file `.env.local` names,
// as the Swift and Gradle plugins read it.
const signing =
  process.env.CONVEX_EMBEDDED_SIGNING_KEY_FILE ?? env.CONVEX_EMBEDDED_SIGNING_KEY_FILE;
// The memory diagnostics' build (`node packages/embedded/bench/native/diagnose.ts`) bundles the
// bench's application under its own entry (`packages/embedded/bench/native/index.tsx`), so the
// device runs the bench's workloads.
const diagnostics = process.env.CONVEX_EMBEDDED_DIAGNOSTICS === "1";
const appDir = diagnostics
  ? path.resolve(workspaceRoot, "packages/embedded/bench/linear")
  : path.resolve(__dirname, "..");
const convexDir = path.join(appDir, "convex");
const localDir = path.join(appDir, "local");
const libDir = path.resolve(__dirname, "../lib");
const config = getDefaultConfig(__dirname);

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

// The demos share the repository's `convex.json`, and the notes app's device-only functions sit
// beside its functions rather than at the root.
module.exports = withConvexEmbedded(config, {
  convexDir,
  local: localDir,
  root: workspaceRoot,
  ...(signing ? { pack: { signingKey: fs.readFileSync(signing, "utf8") } } : {}),
});
