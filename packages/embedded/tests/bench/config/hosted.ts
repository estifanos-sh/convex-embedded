import { playwright } from "vite-plus/test/browser/providers/playwright";
import type { TestProjectInlineConfiguration } from "vitest/config";

import { convexEmbedded } from "../../../src/bundler/vite.js";
import { browserRuntimeLog } from "../../browser/harness/log.js";
import { hostedBench } from "../../config/bench-options.js";
import { hostedRemoteUrl } from "../../config/environment.js";
import { browserAliases, hostedConvexDir, hostedDeployment } from "../../config/paths.js";
import schema from "../../fixture/hosted/schema.js";
import { hostedCommands } from "../harness/commands.js";

const bench = hostedBench();

export const hostedBenchProject = {
  test: {
    browser: {
      commands: hostedCommands,
      enabled: true,
      headless: true,
      instances: [{ browser: "chromium" }],
      provider: playwright() as never,
    },
    include: ["tests/bench/browser/hosted-reconnect.ts", "tests/bench/browser/hosted-scale.ts"],
    name: "hosted-bench",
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
    __CONVEX_EMBEDDED_HOSTED_BENCH_TIMEOUT_MS__: JSON.stringify(Math.min(300_000, bench.timeoutMs)),
  },
  plugins: [convexEmbedded({ convexDir: hostedConvexDir, schema }), browserRuntimeLog()],
  resolve: {
    alias: [...browserAliases],
  },
} satisfies TestProjectInlineConfiguration;
