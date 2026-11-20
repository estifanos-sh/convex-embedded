import { readFile } from "node:fs/promises";
import { dirname, extname, join, normalize, posix } from "node:path";
import { fileURLToPath } from "node:url";
import { build, type Plugin } from "vite";
import { playwright } from "vite-plus/test/browser/providers/playwright";
import { defineConfig } from "vite-plus";
import type { TestProjectInlineConfiguration } from "vitest/config";

import { convexEmbedded } from "../src/bundler/vite.js";
import { aliases } from "./aliases.js";
import { linearCommands } from "./linear/commands.js";
import { linearSizes } from "./linear/sizes.js";
import { mergeCommands } from "./merge/commands.js";
import { signingKey } from "./signing.js";
import schema from "./linear/convex/schema.js";

const convexDir = fileURLToPath(new URL("./linear/convex", import.meta.url));
const localDir = fileURLToPath(new URL("./linear/local", import.meta.url));
const packageUrl = new URL("../", import.meta.url);
const cacheDir = fileURLToPath(new URL("../node_modules/.cache/", import.meta.url));
const TYPES: Record<string, string> = {
  ".js": "text/javascript",
  ".mjs": "text/javascript",
  ".json": "application/json",
  ".wasm": "application/wasm",
};

/** One production build of the bench's subjects: where it is served and built, and its module. */
interface Shipped {
  readonly path: string;
  readonly dir: string;
  /** The subjects' entries it builds, by the name each is served as. */
  readonly entries: readonly string[];
  /** The directory of a store module and sidecar built apart from `dist/wasm`, in their place. */
  readonly wasm?: string;
}

/** Every subject the race ranks or shows, each a production entry of `linear/entries`. */
const ENTRIES = ["embedded", "turso", "indexeddb", "lsm-engine", "hand-oracle"];

/**
 * Every subject as an application ships it: one production build of each subject's entry (the
 * embedded store's worker bundled with the IO probe in front of the package's worker entry,
 * Turso's module with its WASM and worker), served as built files under the bench page's origin
 * rather than through the dev server's transforms. When `EMBEDDED_LINEAR_HEAP` names the
 * heap-counting module's directory (`tools/build.ts wasm --heap`), a second build of the embedded
 * entry on that module is served under its own path for `embedded-heap`. With
 * `EMBEDDED_LINEAR_PREBUILT`, the builds an earlier run of the same race made are served as they
 * are, so every subject's run in a race serves the same bytes.
 */
function shipped(): Plugin {
  const heap = process.env.EMBEDDED_LINEAR_HEAP;
  const builds: Shipped[] = [
    { path: "/linear-shipped/", dir: join(cacheDir, "linear-shipped"), entries: ENTRIES },
    ...(heap === undefined
      ? []
      : [
          {
            path: "/linear-shipped-heap/",
            dir: join(cacheDir, "linear-shipped-heap"),
            entries: ["embedded"],
            wasm: heap,
          },
        ]),
  ];
  return {
    name: "linear-bench:shipped",
    async configureServer(server) {
      if (process.env.EMBEDDED_LINEAR_PREBUILT !== "1") {
        for (const shipped of builds) await shippedBuild(shipped);
      }
      server.middlewares.use((request, response, next) => {
        const url = request.url?.split("?")[0] ?? "";
        const served = builds.find((shipped) => url.startsWith(shipped.path));
        if (served === undefined) return next();
        const path = normalize(join(served.dir, url.slice(served.path.length)));
        if (!path.startsWith(served.dir)) return next();
        readFile(path).then(
          (body) => {
            response.setHeader("Content-Type", TYPES[extname(path)] ?? "application/octet-stream");
            // As a host serves a build's hashed files: a restart takes them, and the code the
            // browser compiled from them, from its caches, as a returning visitor does. Every
            // run's profile is fresh, so no build reads another's.
            response.setHeader("Cache-Control", "public, max-age=31536000, immutable");
            response.setHeader("Cross-Origin-Embedder-Policy", "require-corp");
            response.setHeader("Cross-Origin-Opener-Policy", "same-origin");
            response.setHeader("Cross-Origin-Resource-Policy", "same-origin");
            response.end(body);
          },
          () => next(),
        );
      });
    },
  };
}

async function shippedBuild({ path, dir, entries, wasm }: Shipped): Promise<void> {
  const probe = fileURLToPath(new URL("./linear/worker/store.ts", import.meta.url));
  const packageDist = fileURLToPath(new URL("./dist/", packageUrl));
  await build({
    base: path,
    configFile: false,
    logLevel: "warn",
    root: fileURLToPath(packageUrl),
    plugins: [
      {
        name: "linear-bench:probe",
        enforce: "pre",
        transform(code, id) {
          if (!id.endsWith("/dist/browser.mjs")) return null;
          const worker = 'new URL("./browser-embedded.mjs", import.meta.url)';
          if (!code.includes(worker)) throw new Error("dist/browser.mjs names no worker entry");
          return code.replace(worker, `new URL(${JSON.stringify(probe)}, import.meta.url)`);
        },
      },
      {
        name: "linear-bench:module",
        enforce: "pre",
        transform(code, id) {
          if (wasm === undefined || !id.startsWith(packageDist)) return null;
          let replaced = code;
          for (const file of ["index.wasm", "icu.wasm"]) {
            const relative = `./${posix.relative(dirname(id), join(wasm, file))}`;
            replaced = replaced.replaceAll(
              `new URL("./wasm/${file}", import.meta.url)`,
              `new URL(${JSON.stringify(relative)}, import.meta.url)`,
            );
          }
          return replaced === code ? null : replaced;
        },
      },
      convexEmbedded({ convexDir, local: localDir, schema, pack: { signingKey } }),
    ],
    resolve: { alias: aliases },
    worker: { format: "es" },
    build: {
      // A traced run's profile names the package's functions, as the names WASM build does.
      minify: process.env.EMBEDDED_LINEAR_TRACE === undefined,
      outDir: dir,
      emptyOutDir: true,
      // Turso's module awaits its WASM at the top level.
      target: "esnext",
      rollupOptions: {
        input: Object.fromEntries(
          entries.map((name) => [
            name,
            fileURLToPath(new URL(`./linear/entries/${name}.ts`, import.meta.url)),
          ]),
        ),
        preserveEntrySignatures: "exports-only",
        output: { entryFileNames: "[name].js" },
      },
    },
  });
}

const numbers = (value: string | undefined, fallback: readonly number[]): readonly number[] =>
  value === undefined || value === "" ? fallback : value.split(",").map(Number);

/** The Linear-shaped storage bench in each browser Playwright drives; `run.ts` runs it. */
const projects = (["chromium", "webkit", "firefox"] as const).map(
  (browser) =>
    ({
      define: {
        __LINEAR_BENCH__: JSON.stringify({
          browser,
          scales: numbers(process.env.EMBEDDED_LINEAR_SCALES, [10_000, 100_000]),
          operations: Number(process.env.EMBEDDED_LINEAR_OPERATIONS ?? 200),
          batch: Number(process.env.EMBEDDED_LINEAR_BATCH ?? 500),
          subjects: (
            process.env.EMBEDDED_LINEAR_SUBJECTS ?? "embedded,indexeddb,lsm-engine,turso"
          ).split(","),
          out: process.env.EMBEDDED_LINEAR_OUT ?? null,
          mode: process.env.EMBEDDED_LINEAR_MODE ?? "run",
          id: process.env.EMBEDDED_LINEAR_ID ?? "local",
          trace: process.env.EMBEDDED_LINEAR_TRACE ?? null,
          workloads: process.env.EMBEDDED_LINEAR_WORKLOADS?.split(",") ?? null,
          sizes: linearSizes(process.env),
        }),
      },
      plugins: [
        convexEmbedded({ convexDir, local: localDir, schema, pack: { signingKey } }),
        shipped(),
      ],
      // The test page is cross-origin isolated, so Chromium measures its memory (`jsBytes`).
      server: {
        headers: {
          "Cross-Origin-Embedder-Policy": "require-corp",
          "Cross-Origin-Opener-Policy": "same-origin",
        },
      },
      resolve: { alias: aliases },
      optimizeDeps: { include: ["convex/browser"] },
      test: {
        browser: {
          commands: linearCommands,
          enabled: true,
          headless: true,
          instances: [{ browser }],
          // A persistent profile, as a user's browser has: an incognito context keeps OPFS and
          // IndexedDB in memory, which is not the storage being compared. `run.ts` gives each
          // subject's run a fresh one, which its restart reopens.
          provider: playwright({
            persistentContext:
              process.env.EMBEDDED_LINEAR_PROFILE ??
              `node_modules/.cache/linear-${browser}-userdata`,
            // `measureUserAgentSpecificMemory` otherwise answers at the next collection, up to
            // 20 s later.
            launchOptions:
              browser === "chromium"
                ? {
                    // Full Chromium in its new headless mode: the headless shell does not lock
                    // its renderer to a site, which the measurement requires.
                    channel: "chromium",
                    args: ["--enable-blink-features=ForceEagerMeasureMemory"],
                  }
                : {},
          }) as never,
        },
        fileParallelism: false,
        include: ["bench/race.ts"],
        // A run and its restart serve the page on one port, so the restart's page is the same
        // origin and reads the storage the run left.
        ...(process.env.EMBEDDED_LINEAR_PORT === undefined
          ? {}
          : { api: { port: Number(process.env.EMBEDDED_LINEAR_PORT), strictPort: true } }),
        name: `linear-${browser}`,
        testTimeout: 6 * 60 * 60 * 1000,
      },
    }) satisfies TestProjectInlineConfiguration,
);

/**
 * The merge trace race (`run.ts --race merge`) in each browser: editing traces through the
 * published text CRDTs, each in a worker of its own.
 */
const merges = (["chromium", "webkit", "firefox"] as const).map(
  (browser) =>
    ({
      define: {
        __MERGE_BENCH__: JSON.stringify({
          browser,
          traces: process.env.EMBEDDED_MERGE_TRACES?.split(",") ?? [],
          engines: (process.env.EMBEDDED_MERGE_ENGINES ?? "diamond-types,loro,yjs,automerge").split(
            ",",
          ),
          out: process.env.EMBEDDED_MERGE_OUT ?? null,
        }),
      },
      optimizeDeps: { exclude: ["diamond-types-web", "loro-crdt", "@automerge/automerge"] },
      server: {
        // Chromium measures the agent cluster's memory only for a cross-origin isolated page.
        headers: {
          "Cross-Origin-Embedder-Policy": "require-corp",
          "Cross-Origin-Opener-Policy": "same-origin",
        },
      },
      test: {
        browser: {
          commands: { ...linearCommands, ...mergeCommands },
          enabled: true,
          headless: true,
          instances: [{ browser }],
          provider: playwright({
            launchOptions:
              browser === "chromium"
                ? {
                    // The headless shell has no memory measurement; Chromium's own headless mode does.
                    channel: "chromium",
                    args: ["--enable-blink-features=ForceEagerMeasureMemory"],
                  }
                : {},
          }) as never,
        },
        fileParallelism: false,
        include: ["bench/merge.ts"],
        name: `merge-${browser}`,
        testTimeout: 6 * 60 * 60 * 1000,
      },
    }) satisfies TestProjectInlineConfiguration,
);

/**
 * The A/B harness (`run.ts --race ab`) in each browser: every case's pair in a dedicated worker
 * over the package's WASM store, as the product's worker opens one.
 */
const abs = (["chromium", "webkit", "firefox"] as const).map(
  (browser) =>
    ({
      define: {
        __AB_BENCH__: JSON.stringify({
          browser,
          cases: process.env.EMBEDDED_AB_CASES?.split(",") ?? null,
          rounds: Number(process.env.EMBEDDED_AB_ROUNDS ?? 300),
          items: linearSizes(process.env).items,
          out: process.env.EMBEDDED_AB_OUT ?? null,
        }),
      },
      plugins: [convexEmbedded({ convexDir, local: localDir, schema, pack: { signingKey } })],
      // Isolated for `performance.now()`'s full resolution, which the A/B's timings read.
      server: {
        headers: {
          "Cross-Origin-Embedder-Policy": "require-corp",
          "Cross-Origin-Opener-Policy": "same-origin",
        },
      },
      resolve: { alias: aliases },
      optimizeDeps: { include: ["convex/browser", "convex/server"] },
      worker: { format: "es" },
      test: {
        browser: {
          commands: linearCommands,
          enabled: true,
          headless: true,
          instances: [{ browser }],
          // A persistent profile, so OPFS is the browser's own and not an incognito one in memory.
          provider: playwright({
            persistentContext: `node_modules/.cache/ab-${browser}-userdata`,
            launchOptions: browser === "chromium" ? { channel: "chromium" } : {},
          }) as never,
        },
        fileParallelism: false,
        include: ["bench/ab.ts"],
        name: `ab-${browser}`,
        testTimeout: 6 * 60 * 60 * 1000,
      },
    }) satisfies TestProjectInlineConfiguration,
);

/** The S1 slot gate (`run.ts --race slot`) in each browser, in a dedicated worker. */
const slots = (["chromium", "webkit"] as const).map(
  (browser) =>
    ({
      define: {
        __SLOT_BENCH__: JSON.stringify({ browser, out: process.env.EMBEDDED_SLOT_OUT ?? null }),
      },
      plugins: [convexEmbedded({ convexDir, local: localDir, schema, pack: { signingKey } })],
      resolve: { alias: aliases },
      optimizeDeps: { include: ["convex/browser", "convex/server"] },
      worker: { format: "es" },
      test: {
        browser: {
          commands: linearCommands,
          enabled: true,
          headless: true,
          instances: [{ browser }],
          provider: playwright({
            persistentContext: `node_modules/.cache/slot-${browser}-userdata`,
            launchOptions: browser === "chromium" ? { channel: "chromium" } : {},
          }) as never,
        },
        fileParallelism: false,
        include: ["bench/slot.ts"],
        name: `slot-${browser}`,
        testTimeout: 10 * 60 * 1000,
      },
    }) satisfies TestProjectInlineConfiguration,
);

export default defineConfig({ test: { projects: [...projects, ...merges, ...abs, ...slots] } });
