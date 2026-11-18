import { fileURLToPath } from "node:url";
import { defineConfig } from "vite-plus";

/**
 * The `nearby` check's browser device (`bench/relayed/page.ts` and its worker): the browser module
 * on a dedicated worker, which the check's server hands from `/module/`.
 */
export default defineConfig({
  root: fileURLToPath(new URL("../", import.meta.url)),
  base: "/",
  logLevel: "warn",
  worker: { format: "es" },
  build: {
    outDir: fileURLToPath(new URL("../node_modules/.cache/relayed-build", import.meta.url)),
    emptyOutDir: true,
    target: "esnext",
    minify: false,
    rollupOptions: {
      input: { page: fileURLToPath(new URL("./relayed/page.ts", import.meta.url)) },
      output: { entryFileNames: "[name].js" },
    },
  },
});
