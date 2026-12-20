import { fileURLToPath } from "node:url";
import { defineConfig } from "vite-plus";

const source = (path: string): string =>
  fileURLToPath(new URL(`../../src/${path}`, import.meta.url));

/** The oracle (`bench/oracle/main.ts`) and the deployment's socket the core's `heavy` gate speaks to
 * (`bench/oracle/socket.ts`), bundled for Node: `node node_modules/.cache/oracle-build/oracle.mjs`.
 * The bench application reaches the package by its exports, which name `dist`; each resolves to its
 * `tsdown.config.ts` entry instead, so the deployment's server and component modules are one build
 * of `src`, never a `src` component beside a `dist` server a lane did not rebuild. */
export default defineConfig({
  root: fileURLToPath(new URL("../../", import.meta.url)),
  logLevel: "warn",
  resolve: {
    alias: [
      ["convex.config", "component/convex.config.ts"],
      ["internal/keyrings", "keyrings/keyrings.ts"],
      ["internal/local", "local/generated.ts"],
      ["internal/replicated", "server/module.ts"],
      ["internal/settle", "server/settled.ts"],
      ["internal/transport", "server/transported.ts"],
      ["schema", "schema.ts"],
      ["server", "server.ts"],
      ["values", "values.ts"],
    ].map(([exported = "", path = ""]) => ({
      find: `@estifanos-sh/convex-embedded/${exported}`,
      replacement: source(path),
    })),
  },
  ssr: { noExternal: true },
  build: {
    ssr: true,
    outDir: fileURLToPath(new URL("../../node_modules/.cache/oracle-build", import.meta.url)),
    emptyOutDir: true,
    minify: false,
    // A conflict names the deployment's line that read it (`store.ts`, `Versions.where`).
    sourcemap: true,
    target: "node24",
    rollupOptions: {
      // oxc-parser finds its native binding beside its own module, never inside a bundle.
      external: ["virtual:convex-embedded", "oxc-parser"],
      input: {
        oracle: fileURLToPath(new URL("./main.ts", import.meta.url)),
        socket: fileURLToPath(new URL("./socket.ts", import.meta.url)),
      },
      output: { entryFileNames: "[name].mjs" },
    },
  },
});
