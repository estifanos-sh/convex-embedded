import { hostedRemoteUrl } from "./environment.js";
import { playwright } from "vite-plus/test/browser/providers/playwright";
import type { TestProjectInlineConfiguration } from "vitest/config";

import { browserBench } from "./bench-options.js";
import { convexEmbedded } from "../../src/bundler/vite.js";
import { browserAliases, browserConvexDir, browserLocalDir, localEntryPath } from "./paths.js";
import { browserCommands } from "../browser/harness/commands.js";
import { browserRuntimeLog } from "../browser/harness/log.js";
import { browserBenchCommands } from "../bench/harness/browserCommands.js";
import schema from "../fixture/convex/schema.js";

const bench = browserBench();

function createProject(benchmark: boolean) {
  return {
    define: {
      __CONVEX_EMBEDDED_BROWSER_BENCH__: JSON.stringify(process.env.EMBEDDED_BROWSER_BENCH === "1"),
      __CONVEX_EMBEDDED_BROWSER_BENCH_ITERATIONS__: JSON.stringify(bench.iterations),
      __CONVEX_EMBEDDED_BROWSER_BENCH_OUT__: JSON.stringify(process.env.EMBEDDED_BROWSER_BENCH_OUT),
      __CONVEX_EMBEDDED_BROWSER_BENCH_PROFILE__: JSON.stringify(bench.profile),
      __CONVEX_EMBEDDED_BROWSER_BENCH_ROWS__: JSON.stringify(bench.rowCounts),
      __CONVEX_EMBEDDED_BROWSER_BENCH_STARTUP__: JSON.stringify(
        process.env.EMBEDDED_BROWSER_BENCH_STARTUP === "1",
      ),
      __CONVEX_EMBEDDED_BROWSER_BENCH_SCALE__: JSON.stringify(
        process.env.EMBEDDED_BROWSER_BENCH_SCALE === "1",
      ),
      __CONVEX_EMBEDDED_BROWSER_BENCH_CLIENTS__: JSON.stringify(bench.scaleClients),
      __CONVEX_EMBEDDED_BROWSER_BENCH_DURATION_MS__: JSON.stringify(bench.scaleDurationMs),
      __CONVEX_EMBEDDED_BROWSER_BENCH_SCALE_ROWS__: JSON.stringify(bench.scaleRows),
      __CONVEX_EMBEDDED_BROWSER_BENCH_TIMEOUT_MS__: JSON.stringify(
        Math.min(300_000, bench.timeoutMs),
      ),
      __CONVEX_EMBEDDED_BROWSER_BENCH_TABS__: JSON.stringify(bench.tabs),
      __CONVEX_EMBEDDED_BROWSER_BENCH_WARMUPS__: JSON.stringify(bench.warmups),
      __CONVEX_EMBEDDED_HOSTED_URL__: JSON.stringify(hostedRemoteUrl() ?? null),
    },
    plugins: [
      convexEmbedded({
        convexDir: browserConvexDir,
        local: browserLocalDir,
        schema,
      }),
      browserRuntimeLog(),
    ],
    optimizeDeps: {
      include: [
        "@codemirror/lang-json",
        "@codemirror/lint",
        "@tanstack/devtools",
        "codemirror",
        "convex/browser",
        "solid-js",
        "solid-js/web",
      ],
    },
    resolve: {
      dedupe: ["solid-js"],
      alias: [
        ...browserAliases,
        { find: "@estifanos-sh/convex-embedded/local", replacement: localEntryPath },
      ],
    },
    test: {
      browser: {
        commands: benchmark ? browserBenchCommands : browserCommands,
        enabled: true,
        headless: true,
        instances: [{ browser: "chromium" }],
        provider: playwright() as never,
      },
      fileParallelism: false,
      include: benchmark
        ? ["tests/bench/browser/runtime.ts", "tests/bench/browser/scale.ts"]
        : [
            "tests/browser/artifact.ts",
            "tests/browser/memory.ts",
            "tests/browser/field-author.ts",
            "tests/browser/protocol.ts",
            "tests/browser/runtime.ts",
            "tests/browser/stress.ts",
          ],
      name: benchmark ? "browser-bench" : "browser",
      testTimeout: 30_000,
    },
  } satisfies TestProjectInlineConfiguration;
}

export const browserProject = createProject(false);
export const browserBenchProject = createProject(true);
