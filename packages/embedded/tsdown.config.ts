import {
  copyFileSync,
  existsSync,
  readFileSync,
  readdirSync,
  rmdirSync,
  unlinkSync,
  writeFileSync,
} from "node:fs";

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
  "component/merge/engine": "src/component/merge/engine.ts",
  "component/merge/field": "src/component/merge/field.ts",
  "component/convex.config": "src/component/convex.config.ts",
  "component/_generated/component": "src/component/_generated/component.ts",
  "component/protocol": "src/component/protocol.ts",
  "component/rev": "src/component/rev.ts",
  "component/rows": "src/component/rows.ts",
  "component/schema": "src/component/schema.ts",
  "devtools/index": "src/devtools.ts",
  "expo/index": "src/expo.ts",
  "internal/local": "src/local/generated.ts",
  "internal/storage": "src/storage/binding.ts",
  local: "src/local.ts",
  node: "src/node.ts",
  schema: "src/schema.ts",
  server: "src/server.ts",
  unplugin: "src/unplugin.ts",
  values: "src/values.ts",
  vite: "src/vite.ts",
};

const neverBundle = [
  "virtual:convex-embedded",
  "virtual:convex-embedded/identity",
  "expo",
  "expo-crypto",
  "@tanstack/devtools",
  "solid-js",
  "solid-js/web",
  "solid-js/store",
  /\.wasm$/,
  // The Bun addon entry names its `.node` artifact with a literal specifier so that
  // `bun build --compile` can embed it. Resolving it here would inline a 21 MB binary.
  /\.node$/,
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
    "dist/expo/*.mjs",
    "dist/expo/*.js",
    "dist/expo/*.d.mts",
    "dist/expo/*.d.ts",
    "dist/expo/*.map",
    "dist/internal/*.mjs",
    "dist/internal/*.js",
    "dist/internal/*.d.mts",
    "dist/internal/*.d.ts",
    "dist/internal/*.map",
  ],
  hooks: {
    "build:done": () => {
      // `package.json` is stamped by the release workflow before this build. Carry the exact
      // value into the tarball so post-assembly qualification can prove the runtime and manifest
      // were produced for the same release rather than merely packed from the same checkout.
      writeFileSync(
        new URL("./dist/artifact.json", import.meta.url),
        `${JSON.stringify({ packageVersion: version })}\n`,
      );
      const componentConfig = new URL("./dist/component/convex.config.mjs", import.meta.url);
      if (existsSync(componentConfig)) {
        copyFileSync(
          componentConfig,
          new URL("./dist/component/convex.config.js", import.meta.url),
        );
        unlinkSync(componentConfig);
      }
      const componentSchema = new URL("./dist/component/schema.mjs", import.meta.url);
      if (existsSync(componentSchema)) {
        copyFileSync(componentSchema, new URL("./dist/component/schema.js", import.meta.url));
        unlinkSync(componentSchema);
      }
      const componentModules = [
        "merge",
        "merge/engine",
        "merge/field",
        "file",
        "protocol",
        "rev",
        "rows",
      ];
      for (const file of componentModules) {
        const source = new URL(`./dist/component/${file}.mjs`, import.meta.url);
        if (!existsSync(source)) continue;
        const destination = new URL(`./dist/component/${file}.js`, import.meta.url);
        copyFileSync(source, destination);
        unlinkSync(source);
      }
      for (const file of componentModules) {
        const path = new URL(`./dist/component/${file}.js`, import.meta.url);
        if (!existsSync(path)) continue;
        const source = readFileSync(path, "utf8");
        const rewritten = componentModules.reduce(
          (contents, sibling) => contents.replaceAll(`./${sibling}.mjs`, `./${sibling}.js`),
          source,
        );
        if (rewritten !== source) writeFileSync(path, rewritten);
      }
      const dist = new URL("./dist/", import.meta.url);
      for (const entry of readdirSync(dist).filter((file) => file.endsWith(".mjs"))) {
        const path = new URL(entry, dist);
        const source = readFileSync(path, "utf8");
        const rewritten = [
          "schema",
          "merge",
          "merge/engine",
          "merge/field",
          "file",
          "protocol",
          "rev",
        ].reduce(
          (contents, file) =>
            contents.replaceAll(`./component/${file}.mjs`, `./component/${file}.js`),
          source,
        );
        if (rewritten !== source) writeFileSync(path, rewritten);
      }
      pruneEmptyComponentDirectories();
    },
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

function pruneEmptyComponentDirectories(): void {
  const root = new URL("./dist/component/", import.meta.url);
  if (!existsSync(root)) return;
  for (const entry of readdirSync(root, { withFileTypes: true })) {
    if (!entry.isDirectory()) continue;
    pruneEmptyDirectory(new URL(`${entry.name}/`, root));
  }
}

function pruneEmptyDirectory(directory: URL): void {
  for (const entry of readdirSync(directory, { withFileTypes: true })) {
    if (entry.isDirectory()) pruneEmptyDirectory(new URL(`${entry.name}/`, directory));
  }
  if (readdirSync(directory).length === 0) rmdirSync(directory);
}

/**
 * The Bun addon entry builds alone, and its emitted JavaScript is replaced by transpiling the
 * source.
 *
 * Rolldown answers the literal `require` calls `src/bun/addon.ts` exists for by hoisting a
 * `createRequire` shim into the build's shared runtime chunk, and `main`'s runtime chunk is
 * imported by `dist/browser-embedded.mjs` — so bundling this entry there puts a bare `node:module`
 * import into the graph the browser worker loads. Building it apart keeps that shim out of every
 * other bundle, the same reason `thread` below builds apart under `platform: "browser"`.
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

const thread = defineConfig({
  clean: true,
  deps: {
    alwaysBundle: [/.*/],
    onlyBundle: false,
  },
  dts: false,
  entry: { "browser-worker": "src/browser/worker.ts" },
  format: "esm",
  // An application's bundler copies this worker as an asset, since its URL is computed rather than
  // a `new Worker(new URL(...))` literal, so the browser downloads exactly this file.
  minify: true,
  outDir: "dist/thread",
  // The browser loads this file as a worker; the surface lane pins that it has no top-level
  // imports.
  platform: "browser",
  // `platform: browser` would otherwise emit `.js`; the published path and every `?url` import in
  // the tests reference `browser-worker.mjs`.
  outExtensions: () => ({ js: ".mjs" }),
});

export default defineConfig([main, types, bunAddon, config, metro, thread]);
