import { fileURLToPath } from "node:url";
import { defineConfig } from "vite-plus";

import { convexEmbedded } from "../src/bundler/vite.js";
import { aliases } from "./aliases.js";
import schema from "./linear/convex/schema.js";

/**
 * The Node race as an application's server build makes it: the bench's application through the
 * embedded plugin, so its module graph is generated and its device-only modules stamped, bundled
 * for Node into the modules `tool bench --host node` runs.
 */
export default defineConfig({
  root: fileURLToPath(new URL("../", import.meta.url)),
  logLevel: "warn",
  plugins: [
    convexEmbedded({
      convexDir: fileURLToPath(new URL("./linear/convex", import.meta.url)),
      local: fileURLToPath(new URL("./linear/local", import.meta.url)),
      schema,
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
      // The Linear race, and the replication workloads `tool bench --venue backend` runs, protocol
      // v19's prototype among them.
      input: {
        node: fileURLToPath(new URL("./node.ts", import.meta.url)),
        replication: fileURLToPath(new URL("./replication.ts", import.meta.url)),
        proto: fileURLToPath(new URL("./proto.ts", import.meta.url)),
        checks: fileURLToPath(new URL("./checks.ts", import.meta.url)),
        revisions: fileURLToPath(new URL("./revisions.ts", import.meta.url)),
      },
      output: { entryFileNames: "[name].mjs" },
    },
  },
});
