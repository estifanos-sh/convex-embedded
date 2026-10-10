import { fileURLToPath } from "node:url";

const packageUrl = new URL("../", import.meta.url);
const resolved = (specifier: string) => fileURLToPath(import.meta.resolve(specifier));

/** Where the bench's builds find the package and Convex: its sources and its own dependencies. */
export const aliases = [
  {
    find: "@estifanos-sh/convex-embedded/browser",
    replacement: fileURLToPath(new URL("./dist/browser.mjs", packageUrl)),
  },
  {
    find: "@estifanos-sh/convex-embedded/internal/local",
    replacement: fileURLToPath(new URL("./src/local/generated.ts", packageUrl)),
  },
  {
    find: "@estifanos-sh/convex-embedded/local",
    replacement: fileURLToPath(new URL("./src/local.ts", packageUrl)),
  },
  { find: "convex/browser", replacement: resolved("convex/browser") },
  { find: "convex/server", replacement: resolved("convex/server") },
  { find: "convex/values", replacement: resolved("convex/values") },
  { find: "convex", replacement: resolved("convex") },
];
