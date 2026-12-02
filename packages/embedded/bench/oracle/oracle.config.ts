import { fileURLToPath } from "node:url";
import { defineConfig } from "vite-plus";

/** The oracle (`bench/oracle/main.ts`) and the deployment's socket the core's `heavy` gate speaks to
 * (`bench/oracle/socket.ts`), bundled for Node: `node node_modules/.cache/oracle-build/oracle.mjs`. */
export default defineConfig({
  root: fileURLToPath(new URL("../../", import.meta.url)),
  logLevel: "warn",
  ssr: { noExternal: true },
  build: {
    ssr: true,
    outDir: fileURLToPath(new URL("../../node_modules/.cache/oracle-build", import.meta.url)),
    emptyOutDir: true,
    minify: false,
    target: "node24",
    rollupOptions: {
      external: ["virtual:convex-embedded"],
      input: {
        oracle: fileURLToPath(new URL("./main.ts", import.meta.url)),
        socket: fileURLToPath(new URL("./socket.ts", import.meta.url)),
      },
      output: { entryFileNames: "[name].mjs" },
    },
  },
});
