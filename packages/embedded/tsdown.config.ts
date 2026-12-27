import { existsSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { dirname, join, sep } from "node:path";
import { fileURLToPath } from "node:url";

import { transformWithOxc } from "vite-plus";
import { defineConfig } from "vite-plus/pack";

import { engine } from "./engine.ts";

const tsgo = { path: fileURLToPath(new URL("../../node_modules/.bin/tsrs", import.meta.url)) };

const { version } = JSON.parse(
  readFileSync(new URL("./package.json", import.meta.url), "utf8"),
) as { version: string };

const component = new URL("./src/component/", import.meta.url);

/** The builders `src/component/server.ts` exports, each registering a function. */
const builders = [
  ...readFileSync(new URL("server.ts", component), "utf8").matchAll(
    /^export const (\w+): \w+Builder\b/gm,
  ),
].map(([, name]) => name);

const registers = new RegExp(`^export const \\w+ = (?:${builders.join("|")})\\(`, "m");

/**
 * The component's modules, each shipped as `.js`, the names Convex deploys its functions from: its
 * definition, its schema, and every module exporting a function a builder registers.
 */
const COMPONENT = new Set([
  "component/convex.config",
  "component/schema",
  ...readdirSync(component, { recursive: true, encoding: "utf8" })
    .filter(
      (file) =>
        file.endsWith(".ts") &&
        !file.split(sep).includes("_generated") &&
        registers.test(readFileSync(new URL(file, component), "utf8")),
    )
    .map((file) => `component/${file.slice(0, -".ts".length).split(sep).join("/")}`),
]);

/**
 * The component's modules a builder registers a function in that `COMPONENT` misses: `server.ts`
 * exports its builders as its only values, so a module importing a value from it registers one.
 */
const unshipped = readdirSync(component, { recursive: true, encoding: "utf8" }).filter(
  (file) =>
    file.endsWith(".ts") &&
    !COMPONENT.has(`component/${file.slice(0, -".ts".length).split(sep).join("/")}`) &&
    [
      ...readFileSync(new URL(file, component), "utf8").matchAll(
        /^import \{([^}]*)\} from "(?:\.\.?\/)+server";/gm,
      ),
    ].some(([, names = ""]) =>
      names.split(",").some((name) => name.trim() !== "" && !name.trim().startsWith("type ")),
    ),
);
if (unshipped.length > 0)
  throw new TypeError(
    `component modules a builder registers functions in are not shipped: ${unshipped.join(", ")}`,
  );

const entry = {
  bundler: "src/bundler.ts",
  "browser-embedded": "src/browser/embedded.ts",
  browser: "src/browser.ts",
  bun: "src/bun.ts",
  "bun/worker": "src/bun/worker.ts",
  "component/_generated/component": "src/component/_generated/component.ts",
  ...Object.fromEntries([...COMPONENT].map((name) => [name, `src/${name}.ts`])),
  "devtools/index": "src/devtools.ts",
  "internal/device": "src/server/device/index.ts",
  "internal/keyrings": "src/keyrings/keyrings.ts",
  "internal/pull": "src/server/pull.ts",
  "internal/local": "src/local/generated.ts",
  "internal/platform": "src/bundler/platform.ts",
  "internal/queried": "src/server/queries.ts",
  "internal/replicated": "src/server/module.ts",
  "internal/settle": "src/server/settled.ts",
  "internal/transport": "src/server/transported.ts",
  local: "src/local.ts",
  "native/index": "src/native.ts",
  node: "src/node.ts",
  "node/application": "src/node/application.ts",
  schema: "src/schema.ts",
  table: "src/table.ts",
  server: "src/server.ts",
  test: "src/test.ts",
  unplugin: "src/unplugin.ts",
  values: "src/values.ts",
  vite: "src/vite.ts",
};

/** The entries only a deployment loads: the replicated runtime's subpaths and the component. */
const SERVER = new Set([
  "server",
  "internal/device",
  "internal/keyrings",
  "internal/pull",
  "internal/local",
  "internal/queried",
  "internal/replicated",
  "internal/settle",
  "internal/transport",
  "test",
  ...COMPONENT,
]);

/** The source files an entry reaches by its value and dynamic imports, a type-only import reaching nothing. */
function reached(roots: readonly string[]): Set<string> {
  const seen = new Set<string>();
  const stack = roots.map((root) => fileURLToPath(new URL(root, import.meta.url)));
  for (let file = stack.pop(); file !== undefined; file = stack.pop()) {
    if (seen.has(file) || !existsSync(file)) continue;
    seen.add(file);
    const text = readFileSync(file, "utf8");
    for (const [, statement, dynamic] of text.matchAll(
      /(?:^|\n)\s*(?:import|export)(?!\s+type\b)[^;"']*?["'](\.[^"']+)["']|\bimport\(\s*["'](\.[^"']+)["']/g,
    )) {
      const spec = statement ?? dynamic;
      if (spec === undefined) continue;
      const base = join(dirname(file), spec);
      const found = [
        base,
        `${base}.ts`,
        `${base.replace(/\.m?js$/, "")}.ts`,
        join(base, "index.ts"),
      ];
      for (const candidate of found)
        if (candidate.endsWith(".ts") && existsSync(candidate)) {
          stack.push(candidate);
          break;
        }
    }
  }
  return seen;
}

/**
 * docs/spec/runtime/limits/transactions.yaml, Overhead: the modules only deployment entries reach,
 * one chunk, so a deployed function loads the runtime as one module, never the shared ones a
 * browser or native entry also loads.
 */
const client = reached(
  Object.entries(entry).flatMap(([name, file]) => (SERVER.has(name) ? [] : [`./${file}`])),
);
/**
 * docs/spec/runtime/bundler.yaml, Bundled: a component module registers functions as it loads, and
 * `test` imports every one, so each stays in its own file, never the chunk the device's registrar
 * shares.
 */
const apart = new Set(
  [...COMPONENT, "test"].map((name) => fileURLToPath(new URL(`./src/${name}.ts`, import.meta.url))),
);
/** docs/spec/sync/pages.yaml, Priced: what a page read's crossing reaches, one chunk apart from the runtime's. */
const crossing = reached(["./src/component/rows.ts"]);
const server = (id: string): boolean =>
  id.includes(`${sep}src${sep}`) &&
  id.endsWith(".ts") &&
  !client.has(id) &&
  !crossing.has(id) &&
  !apart.has(id);
/** docs/spec/runtime/bundler.yaml, Written: what a module of queries alone runs. */
const queries = reached(["./src/server/queries.ts"]);

const neverBundle = [
  "virtual:convex-embedded",
  "virtual:convex-embedded/identity",
  /^react-native(\/|$)/,
  "@tanstack/devtools",
  "solid-js",
  "solid-js/web",
  "solid-js/store",
  // The Bun addon entry names its `.node` artifact with a literal specifier so that
  // `bun build --compile` can embed it. Resolving it here would inline a 21 MB binary.
  /\.node$/,
  // The Bun worker loads its addon through that entry, which builds apart (`bunAddon`).
  "@estifanos-sh/convex-embedded/bun/native",
];

// docs/spec/runtime/thread.yaml, Start
const worker = defineConfig({
  clean: false,
  define: { __EMBEDDED_PACKAGE_VERSION__: JSON.stringify(version) },
  dts: false,
  entry: { "node/worker": "src/node/worker.ts" },
  format: "esm",
  deps: { alwaysBundle: [/./], neverBundle: [/\.\/application\.mjs$/] },
  platform: "node",
  plugins: [
    {
      name: "application",
      // From `main`'s build: the application's schema is an instance of that build's classes.
      resolveId: (id: string) =>
        id === "./application" ? { id: "./application.mjs", external: true } : undefined,
    },
  ],
});

const main = defineConfig({
  define: { __EMBEDDED_PACKAGE_VERSION__: JSON.stringify(version) },
  entry,
  format: "esm",
  dts: false,
  // tsdown cleans once for every config in this file, before any builds: each script output under
  // `dist`, so a chunk an earlier build hashed differently never ships. The Rust artifacts
  // `tools/build.ts` writes beside them (`.node`, `.wasm`, `pack`, `icu.dat`) carry no script
  // extension and survive; the engine's module, `wasm/sequence.js`, is written anew by the build that
  // imports it.
  clean: ["dist/**/*.{js,mjs,cjs,ts,mts,cts,map}"],
  // A component's modules ship as `.js`, the names Convex deploys its functions from.
  outputOptions: {
    entryFileNames: (chunk) => (COMPONENT.has(chunk.name) ? "[name].js" : "[name].mjs"),
    codeSplitting: {
      // Apart from `table`, or every chunk that throws an error pulls in `convex/server`.
      groups: [
        // Its own chunk, so only the component modules that fold the field log load its bytes.
        { name: "engine", test: /wasm[\\/]sequence\.js$/, priority: 1 },
        { name: "error", test: /src[\\/]lib[\\/](error|refusal)\.ts$/, priority: 1 },
        { name: "table", test: /src[\\/]schema[\\/](table|meta|shape)\.ts$/ },
        { name: "crossing", test: (id: string) => crossing.has(id) && !client.has(id) },
        {
          name: "queried-server",
          test: (id: string) => server(id) && queries.has(id),
          priority: 1,
          includeDependenciesRecursively: false,
        },
        { name: "server", test: server, includeDependenciesRecursively: false },
      ],
    },
  },
  deps: { neverBundle },
  plugins: [engine],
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
  dts: { tsconfig: "../tsconfig.build.json", emitDtsOnly: true, generator: "tsgo", tsgo },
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
  dts: { tsconfig: "../tsconfig.build.json", generator: "tsgo", tsgo },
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
 * evaluates before its importer's first module, which for the shim is `src/runtime/installed.ts`.
 */
const device = defineConfig({
  clean: false,
  dts: false,
  entry: { "runtime/root": "src/runtime/root.ts" },
  format: "esm",
});

/**
 * The shim's chunks (`src/runtime/chunks.ts`), each its own module the engine evaluates on first use.
 * `streams` takes web-streams-polyfill's `browser` build, the patched file Convex's runtime bundles
 * (`patches/web-streams-polyfill@3.3.3.patch`).
 */
const chunks = ["streams", "inspect", "errors"].map((name) =>
  defineConfig({
    clean: false,
    dts: false,
    entry: { [`runtime/chunks/${name}`]: `src/runtime/chunks/${name}.ts` },
    format: "esm",
    ...(name === "streams"
      ? {
          inputOptions: { resolve: { mainFields: ["browser", "module", "main"] } },
        }
      : {}),
  }),
);

// docs/spec/runtime/bundler.yaml, Bundled
const rev = defineConfig({
  clean: false,
  dts: false,
  entry: { "runtime/rev": "src/component/rev.ts" },
  format: "esm",
  plugins: [
    {
      name: "device-builders",
      resolveId: (id: string, importer?: string) =>
        id === "./server" && importer === fileURLToPath(new URL("rev.ts", component))
          ? fileURLToPath(new URL("device.ts", component))
          : undefined,
    },
  ],
});

const metro = defineConfig({
  clean: false,
  dts: { tsconfig: "../tsconfig.build.json", generator: "tsgo", tsgo },
  entry: { metro: "src/metro.ts" },
  format: ["esm", "cjs"],
  target: "node24",
  deps: { neverBundle: ["unplugin"] },
});

// Config files commonly execute through CommonJS even in ESM applications. Keep the public ESM
// entries in `main`, and emit matching require targets for schemas imported by those configs.
const config = defineConfig({
  clean: false,
  dts: { tsconfig: "../tsconfig.build.json", generator: "tsgo", tsgo },
  entry: {
    schema: "src/schema.ts",
    values: "src/values.ts",
  },
  format: "cjs",
  target: "node24",
});

export default defineConfig([main, worker, types, bunAddon, config, metro, device, ...chunks, rev]);
