import { fileURLToPath } from "node:url";
import { defineConfig } from "vite-plus";

import { convexEmbedded } from "../src/bundler/vite.js";
import { aliases } from "./aliases.js";
import { signingKey } from "./signing.js";
import schema from "./linear/convex/schema.js";

/**
 * The browser devices' page (`bench/tabs/page.ts`) as an application's production build makes
 * it: the bench's application through the embedded plugin over the packed browser entry, its
 * worker and module, which each browser device of `run.ts --host browser --venue backend` serves.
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
      // The relays `run.ts` stood up for the `shared` check, which the deployment's directory
      // hands each device.
      peers: { relays: (process.env.EMBEDDED_BENCH_RELAYS ?? "").split(",").filter(Boolean) },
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
