import { fileURLToPath } from "node:url";
import { defineConfig } from "vite-plus";

/** The `nearby` check's device (`bench/nearby.ts`) bundled for Node: it runs no application. */
export default defineConfig({
  root: fileURLToPath(new URL("../", import.meta.url)),
  logLevel: "warn",
  ssr: { noExternal: true },
  build: {
    ssr: true,
    outDir: fileURLToPath(new URL("../node_modules/.cache/nearby-node-build", import.meta.url)),
    emptyOutDir: true,
    minify: false,
    target: "node24",
    rollupOptions: {
      input: { nearby: fileURLToPath(new URL("./nearby.ts", import.meta.url)) },
      output: { entryFileNames: "[name].mjs" },
    },
  },
});
