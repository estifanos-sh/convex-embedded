import { mkdirSync, writeFileSync } from "node:fs";
import path from "node:path";

import { getTimerTime } from "../../../src/lib/time.js";
import { browserDistPath } from "../../config/paths.js";
import type { PlaywrightCommandContext } from "../../testkit/browser/context.js";
import { runBrowserLatencyBenchmark } from "./latency.js";
import {
  readBrowserLatencyBenchOptions,
  readBrowserScaleBenchOptions,
  readBrowserStartupBenchOptions,
  resolveBenchOutPath,
} from "./options.js";
import { browserScaleBenchOutPath, browserStartupBenchOutPath } from "./paths.js";
import { runBrowserScaleBenchmark } from "./scale.js";
import { runBrowserStartupBenchmark } from "./startup.js";
import type {
  BrowserLatencyBenchOptions,
  BrowserScaleBenchOptions,
  BrowserStartupBenchOptions,
} from "./types.js";

export const browserBenchCommands = {
  embeddedBrowserLatencyBenchmark: async (
    commandContext: unknown,
    options: BrowserLatencyBenchOptions,
  ) => {
    const context = commandContext as PlaywrightCommandContext;
    const benchOptions = readBrowserLatencyBenchOptions(options);
    const { browserUrl, pageUrl } = browserBenchmarkUrls(context, "bench");
    const report = await runBrowserLatencyBenchmark(context, pageUrl, browserUrl, benchOptions);
    return writeBenchmarkReport(benchOptions.out, undefined, report);
  },
  embeddedBrowserStartupBenchmark: async (
    commandContext: unknown,
    options: BrowserStartupBenchOptions,
  ) => {
    const context = commandContext as PlaywrightCommandContext;
    const benchOptions = readBrowserStartupBenchOptions(options);
    const { browserUrl, pageUrl } = browserBenchmarkUrls(context, "bench");
    const report = await runBrowserStartupBenchmark(context, pageUrl, browserUrl, benchOptions);
    return writeBenchmarkReport(benchOptions.out, browserStartupBenchOutPath, report);
  },
  embeddedBrowserScaleBenchmark: async (
    commandContext: unknown,
    options: BrowserScaleBenchOptions,
  ) => {
    const context = commandContext as PlaywrightCommandContext;
    const benchOptions = readBrowserScaleBenchOptions(options);
    const { browserUrl, pageUrl } = browserBenchmarkUrls(context, "scale");
    const report = await runBrowserScaleBenchmark(context, pageUrl, browserUrl, benchOptions);
    return writeBenchmarkReport(benchOptions.out, browserScaleBenchOutPath, report);
  },
};

function browserBenchmarkUrls(
  context: PlaywrightCommandContext,
  kind: "bench" | "scale",
): { browserUrl: string; pageUrl: string } {
  const browserUrl = `/@fs${browserDistPath}`;
  const pageUrl = new URL("/__convex_embedded_page", context.page.url()).toString();
  return { browserUrl: `${browserUrl}?${kind}=${getTimerTime()}`, pageUrl };
}

function writeBenchmarkReport<T>(out: string | undefined, fallback: string | undefined, report: T) {
  const outPath = resolveBenchOutPath(out, fallback);
  mkdirSync(path.dirname(outPath), { recursive: true });
  writeFileSync(outPath, `${JSON.stringify(report, null, 2)}\n`, "utf8");
  return { outPath, report };
}
