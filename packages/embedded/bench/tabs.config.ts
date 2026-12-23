import { fileURLToPath } from "node:url";
import { defineConfig } from "vite-plus";

import { convexEmbedded } from "../src/bundler/vite.js";
import { signingKey } from "./benchkey.js";
import schema from "./linear/convex/schema.js";
import { aliases } from "./node.config.js";

/**
 * The `browser` row's page (`bench/tabs/page.ts`) as an application's production build makes it:
 * the bench's application through the embedded plugin over the packed browser entry, its worker
 * and module.
 */
export default defineConfig({
  root: fileURLToPath(new URL("../", import.meta.url)),
  base: "/",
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
  worker: { format: "es" },
  build: {
    outDir: fileURLToPath(new URL("../node_modules/.cache/tabs-build", import.meta.url)),
    emptyOutDir: true,
    target: "esnext",
    rollupOptions: {
      input: { page: fileURLToPath(new URL("./tabs/page.ts", import.meta.url)) },
      output: { entryFileNames: "[name].js" },
    },
  },
});
