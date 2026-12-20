import { fileURLToPath } from "node:url";
import { defineConfig } from "vite-plus";

import { convexEmbedded } from "../src/bundler/vite.js";
import { signingKey } from "./benchkey.js";
import schema from "./linear/convex/schema.js";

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

/**
 * The Node entries as an application's server build makes them: the bench's application through
 * the embedded plugin, so its module graph is generated and its device-only modules stamped,
 * bundled for Node into the modules `run.ts --race gates` runs, whose build also writes the
 * application's signed pack (`linear/convex/_embedded/contract.pack`).
 */
export default defineConfig({
  root: fileURLToPath(new URL("../", import.meta.url)),
  logLevel: "warn",
  plugins: [
    convexEmbedded({
      convexDir: fileURLToPath(new URL("./linear/convex", import.meta.url)),
      local: fileURLToPath(new URL("./linear/local", import.meta.url)),
      schema,
      pack: { signingKey },
    }),
  ],
  resolve: { alias: aliases },
  ssr: { noExternal: true },
  build: {
    ssr: true,
    outDir: fileURLToPath(new URL("../node_modules/.cache/linear-node-build", import.meta.url)),
    emptyOutDir: true,
    minify: false,
    target: "node24",
    rollupOptions: {
      // The native build's profile training, and the store thread it runs its device on.
      input: {
        "device-worker": fileURLToPath(new URL("./linear/device-worker.ts", import.meta.url)),
        pgo: fileURLToPath(new URL("./pgo.ts", import.meta.url)),
      },
      output: { entryFileNames: "[name].mjs" },
    },
  },
});
