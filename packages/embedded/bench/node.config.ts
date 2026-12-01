import { fileURLToPath } from "node:url";
import { defineConfig } from "vite-plus";

import { convexEmbedded } from "../src/bundler/vite.js";
import { aliases } from "./aliases.js";
import { signingKey } from "./signing.js";
import schema from "./linear/convex/schema.js";

/**
 * The Node checks as an application's server build makes them: the bench's application through the
 * embedded plugin, so its module graph is generated and its device-only modules stamped, bundled
 * for Node into the modules `run.ts --host node` runs.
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
      // The checks `run.ts --race product` runs, the S1 slot gate, the lease gate, the native build's profile training, and the store
      // thread each of them runs its device on.
      input: {
        "device-worker": fileURLToPath(new URL("./linear/device-worker.ts", import.meta.url)),
        checks: fileURLToPath(new URL("./checks.ts", import.meta.url)),
        revisions: fileURLToPath(new URL("./revisions.ts", import.meta.url)),
        slot: fileURLToPath(new URL("./slot/node.ts", import.meta.url)),
        lease: fileURLToPath(new URL("./lease/node.ts", import.meta.url)),
        pgo: fileURLToPath(new URL("./pgo.ts", import.meta.url)),
      },
      // The browser devices' driver, which launches its browsers from its own install.
      external: ["playwright"],
      output: { entryFileNames: "[name].mjs" },
    },
  },
});
