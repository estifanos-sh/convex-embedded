import { fileURLToPath } from "node:url";
import { defineConfig } from "vite-plus";

/**
 * The walker's TypeScript parity runner and cost calibration (`bench/walker.ts`), bundled for
 * Node into the module `tool bench --race merge` runs.
 */
export default defineConfig({
  root: fileURLToPath(new URL("../", import.meta.url)),
  logLevel: "warn",
  ssr: { noExternal: true },
  build: {
    ssr: true,
    outDir: fileURLToPath(new URL("../node_modules/.cache/walker-build", import.meta.url)),
    emptyOutDir: true,
    minify: false,
    target: "node24",
    rollupOptions: {
      input: { walker: fileURLToPath(new URL("./walker.ts", import.meta.url)) },
      output: { entryFileNames: "[name].mjs" },
    },
  },
});
