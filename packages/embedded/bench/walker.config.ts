import { fileURLToPath } from "node:url";
import { defineConfig } from "vite-plus";
import { engine } from "../engine.ts";

/**
 * The walker's TypeScript parity runner (`bench/walker.ts`), bundled for
 * Node into the module `run.ts --race gates` runs.
 */
export default defineConfig({
  root: fileURLToPath(new URL("../", import.meta.url)),
  logLevel: "warn",
  ssr: { noExternal: true },
  plugins: [
    engine,
    {
      name: "stub-react-native",
      enforce: "pre",
      resolveId(id) {
        if (id === "react-native") return "\0react-native";
      },
      load(id) {
        if (id === "\0react-native") {
          return "export const AppState = { addEventListener: () => ({ remove: () => undefined }) };";
        }
      },
    },
  ],
  build: {
    ssr: true,
    outDir: fileURLToPath(new URL("../node_modules/.cache/walker-build", import.meta.url)),
    emptyOutDir: true,
    minify: false,
    target: "node24",
    rollupOptions: {
      // The worker's bundled runtime, which the follower relay (`walker/clones.ts`) never opens.
      external: ["virtual:convex-embedded"],
      input: { walker: fileURLToPath(new URL("./walker.ts", import.meta.url)) },
      output: { entryFileNames: "[name].mjs" },
    },
  },
});
