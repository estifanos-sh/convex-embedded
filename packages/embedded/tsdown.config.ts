import {
  copyFileSync,
  existsSync,
  readFileSync,
  readdirSync,
  unlinkSync,
  writeFileSync,
} from "node:fs";

import { fileURLToPath } from "node:url";

import { ModuleKind, ScriptTarget, transpileModule } from "typescript";
import solid from "vite-plugin-solid";
import { defineConfig } from "vite-plus/pack";

const { version } = JSON.parse(
  readFileSync(new URL("./package.json", import.meta.url), "utf8"),
) as { version: string };
const crdtArtifacts = ["scalar", "verify", "loro"] as const;

const main = defineConfig({
  define: { __EMBEDDED_PACKAGE_VERSION__: JSON.stringify(version) },
  plugins: [solid()],
  entry: {
    bundler: "src/bundler.ts",
    "browser-embedded": "src/browser/embedded.ts",
    browser: "src/browser.ts",
    bun: "src/bun.ts",
    "component/crdt": "src/component/crdt.ts",
    "component/crdt/field": "src/component/crdt/field.ts",
    "component/convex.config": "src/component/convex.config.ts",
    "component/_generated/component": "src/component/_generated/component.ts",
    "component/file": "src/component/file.ts",
    "component/mutation": "src/component/mutation.ts",
    "component/protocol": "src/component/protocol.ts",
    "component/remote/client": "src/component/remote/client.ts",
    "component/rev": "src/component/rev.ts",
    "component/schema": "src/component/schema.ts",
    "devtools/index": "src/devtools.ts",
    "devtools/testing": "src/devtools/testing.ts",
    "devtools/vite": "src/devtools/vite.ts",
    "expo/index": "src/expo.ts",
    "internal/client": "src/runtime/client.ts",
    "internal/candidate": "src/storage/candidate.ts",
    "internal/local": "src/internal/local.ts",
    "internal/storage": "src/storage/binding.ts",
    local: "src/local.ts",
    node: "src/node.ts",
    schema: "src/schema.ts",
    server: "src/server.ts",
    text: "src/text.ts",
    unplugin: "src/unplugin.ts",
    values: "src/values.ts",
    vite: "src/vite.ts",
  },
  format: "esm",
  dts: true,
  // Clean only the JS/types this config emits plus stale native artifacts from the old root package
  // layout. `dist/wasm` is produced by the separate wasm script and must survive `vp pack`.
  clean: [
    "dist/*.mjs",
    "dist/*.mts",
    "dist/*.d.mts",
    "dist/*.d.ts",
    "dist/*.map",
    "dist/bun/*.mjs",
    "dist/bun/*.d.mts",
    "dist/bun/*.map",
    "dist/component/*.mjs",
    "dist/component/*.js",
    "dist/component/*.d.mts",
    "dist/component/*.d.ts",
    "dist/component/*.map",
    "dist/component/_generated/*.mjs",
    "dist/component/_generated/*.d.mts",
    "dist/component/_generated/*.map",
    "dist/devtools/*.mjs",
    "dist/devtools/*.d.mts",
    "dist/devtools/*.map",
    "dist/expo/*.mjs",
    "dist/expo/*.d.mts",
    "dist/expo/*.map",
    "dist/internal/*.mjs",
    "dist/internal/*.d.mts",
    "dist/internal/*.map",
  ],
  hooks: {
    "build:done": () => {
      // `package.json` is stamped by the release workflow before this build. Carry the exact
      // value into the tarball so post-assembly qualification can prove the runtime and manifest
      // were produced for the same release rather than merely packed from the same checkout.
      writeFileSync(
        new URL("./dist/artifact.json", import.meta.url),
        `${JSON.stringify({ format: 1, packageVersion: version })}\n`,
      );
      const componentConfig = new URL("./dist/component/convex.config.mjs", import.meta.url);
      if (existsSync(componentConfig)) {
        copyFileSync(
          componentConfig,
          new URL("./dist/component/convex.config.js", import.meta.url),
        );
      }
      const componentSchema = new URL("./dist/component/schema.mjs", import.meta.url);
      if (existsSync(componentSchema)) {
        copyFileSync(componentSchema, new URL("./dist/component/schema.js", import.meta.url));
        unlinkSync(componentSchema);
      }
      for (const artifact of crdtArtifacts) {
        const source = new URL(`./src/component/crdt/${artifact}.wasm`, import.meta.url);
        if (existsSync(source)) {
          copyFileSync(source, new URL(`./dist/component/crdt/${artifact}.wasm`, import.meta.url));
        }
      }
      const outputArtifacts = readdirSync(new URL("./dist/component/crdt/", import.meta.url))
        .filter((entry) => entry.endsWith(".wasm"))
        .sort();
      if (
        outputArtifacts.join("\\n") !==
        crdtArtifacts
          .map((artifact) => `${artifact}.wasm`)
          .sort()
          .join("\\n")
      ) {
        throw new Error(`CRDT package artifact audit failed: ${outputArtifacts.join(", ")}`);
      }
      const componentModules = [
        "crdt",
        "crdt/field",
        "file",
        "mutation",
        "protocol",
        "remote/client",
        "rev",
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
          "crdt",
          "crdt/field",
          "file",
          "mutation",
          "protocol",
          "remote/client",
          "rev",
        ].reduce(
          (contents, file) =>
            contents.replaceAll(`./component/${file}.mjs`, `./component/${file}.js`),
          source,
        );
        if (rewritten !== source) writeFileSync(path, rewritten);
      }
      for (const file of ["api.mjs", "api.d.mts"]) {
        const path = new URL(`./dist/component/${file}`, import.meta.url);
        if (!existsSync(path)) continue;
        const source = readFileSync(path, "utf8");
        writeFileSync(path, source.replaceAll("./schema.mjs", "./schema.js"));
      }
    },
  },
  deps: {
    neverBundle: [
      "virtual:convex-embedded",
      "virtual:convex-embedded/identity",
      "expo",
      "expo-crypto",
      "@tanstack/devtools",
      "@tanstack/devtools-vite",
      "solid-js",
      "solid-js/web",
      "solid-js/store",
      /\.wasm$/,
      // The Bun addon entry names its `.node` artifact with a literal specifier so that
      // `bun build --compile` can embed it. Resolving it here would inline a 21 MB binary.
      /\.node$/,
    ],
  },
});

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
  dts: true,
  entry: { "bun/native": "src/bun/addon.ts" },
  format: "esm",
  hooks: {
    "build:done": () => {
      const addonSource = new URL("./src/bun/addon.ts", import.meta.url);
      writeFileSync(
        new URL("./dist/bun/native.mjs", import.meta.url),
        transpileModule(readFileSync(addonSource, "utf8"), {
          compilerOptions: { module: ModuleKind.ESNext, target: ScriptTarget.ESNext },
          fileName: fileURLToPath(addonSource),
        }).outputText,
      );
    },
  },
  deps: { neverBundle: [/\.node$/] },
});

const metro = defineConfig({
  clean: false,
  dts: true,
  entry: { metro: "src/metro.ts" },
  format: ["esm", "cjs"],
  target: "node20.19",
  deps: { neverBundle: ["unplugin"] },
});

// Config files commonly execute through CommonJS even in ESM applications. Keep the public ESM
// entries in `main`, and emit matching require targets for schemas imported by those configs.
const config = defineConfig({
  clean: false,
  dts: true,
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
  outDir: "dist/thread",
  // Without this the bundler assumes Node and injects a `createRequire` shim to give the bundled
  // emnapi packages a `__require`, which is a bare `node:module` import in a file the browser
  // loads as a worker. The surface lane pins that this entry has no top-level imports.
  platform: "browser",
  // `platform: browser` would otherwise emit `.js`; the published path and every `?url` import in
  // the tests reference `browser-worker.mjs`.
  outExtensions: () => ({ js: ".mjs" }),
});

export default defineConfig([main, bunAddon, config, metro, thread]);
