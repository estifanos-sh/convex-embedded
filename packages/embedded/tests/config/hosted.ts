import { hostedRemoteUrl } from "./environment.js";
import { playwright } from "vite-plus/test/browser/providers/playwright";
import type { TestProjectInlineConfiguration } from "vitest/config";

import { hostedBench } from "./bench-options.js";
import { convexEmbedded } from "../../src/bundler/vite.js";
import { hostedCommands } from "../bench/harness/commands.js";
import { replicationCommands } from "../replication/harness/commands.js";
import { browserAliases, hostedDeployment, hostedConvexDir } from "./paths.js";
import { browserRuntimeLog } from "../browser/harness/log.js";
import schema from "../fixture/hosted/schema.js";

const bench = hostedBench();

function createProject(benchmark: boolean) {
  return {
    test: {
      browser: {
        commands: benchmark ? hostedCommands : replicationCommands,
        enabled: true,
        headless: true,
        instances: [{ browser: "chromium" }],
        provider: playwright() as never,
      },
      include: benchmark
        ? ["tests/bench/browser/hosted-reconnect.ts", "tests/bench/browser/hosted-scale.ts"]
        : ["tests/replication/browser.ts"],
      name: benchmark ? "hosted-bench" : "replication",
      testTimeout: 120_000,
    },
    define: {
      __CONVEX_EMBEDDED_HOSTED_URL__: JSON.stringify(hostedRemoteUrl() ?? null),
      __CONVEX_EMBEDDED_HOSTED_BENCH_SCALE__: JSON.stringify(
        process.env.EMBEDDED_HOSTED_BENCH_SCALE === "1",
      ),
      __CONVEX_EMBEDDED_HOSTED_BENCH_RECONNECT_VOLUME__: JSON.stringify(
        process.env.EMBEDDED_HOSTED_BENCH_RECONNECT_VOLUME === "1",
      ),
      __CONVEX_EMBEDDED_HOSTED_BENCH_CLIENTS__: JSON.stringify(bench.clients),
      __CONVEX_EMBEDDED_HOSTED_BENCH_DEPLOYMENT__: JSON.stringify(
        process.env.EMBEDDED_HOSTED_BENCH_DEPLOYMENT ?? hostedDeployment ?? null,
      ),
      __CONVEX_EMBEDDED_HOSTED_BENCH_WRITES__: JSON.stringify(bench.writes),
      __CONVEX_EMBEDDED_HOSTED_BENCH_OUT__: JSON.stringify(process.env.EMBEDDED_HOSTED_BENCH_OUT),
      __CONVEX_EMBEDDED_HOSTED_BENCH_REVS__: JSON.stringify(bench.scaleRevs),
      __CONVEX_EMBEDDED_HOSTED_BENCH_SKIP_REV_LIST__: JSON.stringify(
        process.env.EMBEDDED_HOSTED_BENCH_SKIP_REV_LIST === "1",
      ),
      __CONVEX_EMBEDDED_HOSTED_BENCH_TIMEOUT_MS__: JSON.stringify(
        Math.min(300_000, bench.timeoutMs),
      ),
    },
    plugins: [convexEmbedded({ convexDir: hostedConvexDir, schema }), browserRuntimeLog()],
    resolve: {
      alias: [...browserAliases],
    },
  } satisfies TestProjectInlineConfiguration;
}

export const hostedProject = createProject(false);
export const hostedBenchProject = createProject(true);
