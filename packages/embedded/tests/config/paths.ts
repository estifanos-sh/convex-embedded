import { fileURLToPath } from "node:url";
import { convexDeployment } from "./environment.js";

const packageRootUrl = new URL("../../", import.meta.url);
export const packageRoot = fileURLToPath(packageRootUrl);
export const browserDistPath = fileURLToPath(new URL("./dist/browser.mjs", packageRootUrl));
export const devtoolsDistPath = fileURLToPath(new URL("./dist/devtools/index.mjs", packageRootUrl));
/** Internal browser-harness seam; intentionally not a package export. */
export const devtoolsTestingDistPath = fileURLToPath(
  new URL("./dist/devtools/testing.mjs", packageRootUrl),
);
export const hostedConvexDir = fileURLToPath(new URL("./tests/fixture/hosted", packageRootUrl));
export const hostedFixtureDir = fileURLToPath(new URL("./tests/fixture", packageRootUrl));
export const browserConvexDir = fileURLToPath(new URL("./tests/browser/convex", packageRootUrl));
export const browserLocalDir = fileURLToPath(new URL("./tests/browser/local", packageRootUrl));
export const localEntryPath = fileURLToPath(new URL("./src/local.ts", packageRootUrl));
export const localInternalEntryPath = fileURLToPath(
  new URL("./src/local/generated.ts", packageRootUrl),
);
export const convexPath = fileURLToPath(import.meta.resolve("convex"));
export const convexBrowserPath = fileURLToPath(import.meta.resolve("convex/browser"));
export const convexServerPath = fileURLToPath(import.meta.resolve("convex/server"));
export const convexValuesPath = fileURLToPath(import.meta.resolve("convex/values"));
export const browserAliases = [
  { find: "@estifanos-sh/convex-embedded/browser", replacement: browserDistPath },
  { find: "@estifanos-sh/convex-embedded/internal/local", replacement: localInternalEntryPath },
  { find: "convex/browser", replacement: convexBrowserPath },
  { find: "convex/server", replacement: convexServerPath },
  { find: "convex/values", replacement: convexValuesPath },
  { find: "convex", replacement: convexPath },
];
export const hostedDeployment = convexDeployment();
