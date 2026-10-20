import { readFileSync, writeFileSync } from "node:fs";

import { fileURLToPath } from "node:url";

import { transformWithOxc } from "vite-plus";
import { defineConfig } from "vite-plus/pack";

const { version } = JSON.parse(
  readFileSync(new URL("./package.json", import.meta.url), "utf8"),
) as { version: string };

const entry = {
  bundler: "src/bundler.ts",
  "browser-embedded": "src/browser/embedded.ts",
  browser: "src/browser.ts",
  bun: "src/bun.ts",
  "bun/worker": "src/bun/worker.ts",
  "component/convex.config": "src/component/convex.config.ts",
  "component/_generated/component": "src/component/_generated/component.ts",
  "component/protocol": "src/component/protocol.ts",
  "component/sequencer": "src/component/sequencer.ts",
  "component/rev": "src/component/rev.ts",
  "component/rows": "src/component/rows.ts",
  "component/schema": "src/component/schema.ts",
  "devtools/index": "src/devtools.ts",
  "internal/device": "src/server/device/index.ts",
  "internal/local": "src/local/generated.ts",
  local: "src/local.ts",
  "native/index": "src/native.ts",
  node: "src/node.ts",
  "node/worker": "src/node/worker.ts",
  schema: "src/schema.ts",
  server: "src/server.ts",
  unplugin: "src/unplugin.ts",
  values: "src/values.ts",
  vite: "src/vite.ts",
};

const COMPONENT = new Set([
  "component/convex.config",
  "component/schema",
  "component/protocol",
  "component/rev",
  "component/rows",
  "component/sequencer",
]);

const neverBundle = [
  "virtual:convex-embedded",
  "virtual:convex-embedded/identity",
  /^react-native(\/|$)/,
  "@tanstack/devtools",
  "solid-js",
  "solid-js/web",
  "solid-js/store",
  /\.wasm$/,
  // The Bun addon entry names its `.node` artifact with a literal specifier so that
  // `bun build --compile` can embed it. Resolving it here would inline a 21 MB binary.
  /\.node$/,
  // The Bun worker loads its addon through that entry, which builds apart (`bunAddon`).
  "@estifanos-sh/convex-embedded/bun/native",
];

const main = defineConfig({
  define: { __EMBEDDED_PACKAGE_VERSION__: JSON.stringify(version) },
  entry,
  format: "esm",
  dts: false,
  // Clean only artifacts this config can replace. `dist/wasm` comes from the separate wasm script
  // and must survive `vp pack`.
  clean: [
    "dist/*.mjs",
    "dist/*.js",
    "dist/*.mts",
    "dist/*.d.mts",
    "dist/*.d.ts",
    "dist/*.map",
    "dist/bun/*.mjs",
    "dist/bun/*.js",
    "dist/bun/*.d.mts",
    "dist/bun/*.d.ts",
    "dist/bun/*.map",
    "dist/node/*.mjs",
    "dist/node/*.js",
    "dist/node/*.d.mts",
    "dist/node/*.d.ts",
    "dist/node/*.map",
    "dist/component/**/*.mjs",
    "dist/component/**/*.js",
    "dist/component/**/*.d.mts",
    "dist/component/**/*.d.ts",
    "dist/component/**/*.map",
    "dist/devtools/*.mjs",
    "dist/devtools/*.js",
    "dist/devtools/*.d.mts",
    "dist/devtools/*.d.ts",
    "dist/devtools/*.map",
    "dist/native/*.mjs",
    "dist/native/*.js",
    "dist/native/*.d.mts",
    "dist/native/*.d.ts",
    "dist/native/*.map",
    "dist/internal/*.mjs",
    "dist/internal/*.js",
    "dist/internal/*.d.mts",
    "dist/internal/*.d.ts",
    "dist/internal/*.map",
  ],
  // A component's modules ship as `.js`, the names Convex deploys its functions from.
  outputOptions: {
    entryFileNames: (chunk) => (COMPONENT.has(chunk.name) ? "[name].js" : "[name].mjs"),
  },
  deps: { neverBundle },
});

/**
 * `main`'s declarations build apart. Bundled together, rolldown shares one runtime chunk between the
 * JavaScript and the declarations, and a namespace import (`import * as wire`) can land its
 * `__exportAll` helper in a `.d.mts` chunk that the JavaScript then imports.
 */
const types = defineConfig({
  clean: false,
  entry,
  format: "esm",
  dts: { tsconfig: "tsconfig.build.json", emitDtsOnly: true },
  deps: { neverBundle },
});

/**
 * The Bun addon entry builds alone, and its emitted JavaScript is replaced by transpiling the
 * source.
 *
 * Rolldown answers the literal `require` calls `src/bun/addon.ts` exists for by hoisting a
 * `createRequire` shim into the build's shared runtime chunk, and `main`'s runtime chunk is
 * imported by `dist/browser-embedded.mjs` — so bundling this entry there puts a bare `node:module`
 * import into the graph the browser worker loads. Building it apart keeps that shim out of every
 * other bundle.
 *
 * The bundled JavaScript is unusable either way: the shim resolves at runtime, and a runtime
 * resolution is exactly what `bun build --compile` cannot embed. Transpiling carries the literal
 * `require` calls through to the published file. The declaration tsdown produced is correct and is
 * left alone.
 */
const bunAddon = defineConfig({
  clean: false,
  dts: { tsconfig: "tsconfig.build.json" },
  entry: { "bun/native": "src/bun/addon.ts" },
  format: "esm",
  hooks: {
    "build:done": async () => {
      const addonSource = new URL("./src/bun/addon.ts", import.meta.url);
      const { code } = await transformWithOxc(
        readFileSync(addonSource, "utf8"),
        fileURLToPath(addonSource),
      );
      writeFileSync(new URL("./dist/bun/native.mjs", import.meta.url), code);
    },
  },
  deps: { neverBundle: [/\.node$/] },
});

/**
 * The device shim and the embedded component's `rev` module, each a self-contained module the
 * packer bundles into a pack (`src/bundler/packer.ts`), and `convex` an import the packer resolves
 * as it does the application's. Each is its own build, so no chunk is shared: an imported chunk
 * evaluates before its importer's first module, which for the shim is `src/device/installed.ts`.
 */
const device = defineConfig({
  clean: ["dist/device/**/*.mjs"],
  dts: false,
  entry: { "device/root": "src/device/root.ts" },
  format: "esm",
});

/** The shim's chunks (`src/device/chunks.ts`), each its own module the engine evaluates on first use. */
const chunks = ["streams", "inspect"].map((name) =>
  defineConfig({
    clean: false,
    dts: false,
    entry: { [`device/chunks/${name}`]: `src/device/chunks/${name}.ts` },
    format: "esm",
  }),
);

const rev = defineConfig({
  clean: false,
  dts: false,
  entry: { "device/rev": "src/component/local.ts" },
  format: "esm",
});

const metro = defineConfig({
  clean: false,
  dts: { tsconfig: "tsconfig.build.json" },
  entry: { metro: "src/metro.ts" },
  format: ["esm", "cjs"],
  target: "node20.19",
  deps: { neverBundle: ["unplugin"] },
});

// Config files commonly execute through CommonJS even in ESM applications. Keep the public ESM
// entries in `main`, and emit matching require targets for schemas imported by those configs.
const config = defineConfig({
  clean: false,
  dts: { tsconfig: "tsconfig.build.json" },
  entry: {
    schema: "src/schema.ts",
    values: "src/values.ts",
  },
  format: "cjs",
  target: "node20.19",
});

export default defineConfig([main, types, bunAddon, config, metro, device, ...chunks, rev]);
