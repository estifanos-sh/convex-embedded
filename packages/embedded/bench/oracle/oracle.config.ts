import { fileURLToPath } from "node:url";
import { defineConfig } from "vite-plus";

import { EXPORTS } from "./exports";

const source = (path: string): string =>
  fileURLToPath(new URL(`../../src/${path}`, import.meta.url));

/** The growth sweep (`bench/oracle/sweep.ts`) and the deployment's socket the core's gates speak to
 * (`bench/oracle/socket.ts`), bundled for Node: `node node_modules/.cache/oracle-build/sweep.mjs`.
 * The bench application reaches the package by its exports, which name `dist`; each resolves to its
 * `tsdown.config.ts` entry instead, so the deployment's server and component modules are one build
 * of `src`, never a `src` component beside a `dist` server a lane did not rebuild. */
export default defineConfig({
  root: fileURLToPath(new URL("../../", import.meta.url)),
  logLevel: "warn",
  resolve: {
    alias: EXPORTS.map(([exported, path]) => ({
      find: `@estifanos-sh/convex-embedded/${exported}`,
      replacement: source(path),
    })).concat(
      // convex-js's own builders (`bench/oracle/builders.ts`) and patch encoder
      // (`bench/oracle/replay.ts`), which its exports leave out.
      [
        ["index_range", "server/impl/index_range_builder_impl"],
        ["filter", "server/impl/filter_builder_impl"],
        ["value", "values/value"],
      ].map(([name, path]) => ({
        find: `convex-js/${name}`,
        replacement: fileURLToPath(
          new URL(`../../node_modules/convex/dist/esm/${path}.js`, import.meta.url),
        ),
      })),
      {
        find: "./installed",
        replacement: fileURLToPath(new URL("./uninstalled.ts", import.meta.url)),
      },
    ),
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
      // oxc-parser and esbuild find their native binaries beside their own modules, never inside a
      // bundle.
      external: ["virtual:convex-embedded", "oxc-parser", "esbuild"],
      input: {
        sweep: fileURLToPath(new URL("./sweep.ts", import.meta.url)),
        socket: fileURLToPath(new URL("./socket.ts", import.meta.url)),
        reserved: fileURLToPath(new URL("./reserved.ts", import.meta.url)),
        signers: fileURLToPath(new URL("./signers.ts", import.meta.url)),
        reaped: fileURLToPath(new URL("./reaped.ts", import.meta.url)),
        filings: fileURLToPath(new URL("./filings.ts", import.meta.url)),
        declared: fileURLToPath(new URL("./declared.ts", import.meta.url)),
      },
      output: { entryFileNames: "[name].mjs" },
    },
  },
});
