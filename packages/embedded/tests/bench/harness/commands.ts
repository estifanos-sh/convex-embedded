import { mkdirSync, writeFileSync } from "node:fs";
import path from "node:path";

import { getTimerTime } from "../../../src/lib/time.js";
import { browserDistPath } from "../../config/paths.js";
import type { PlaywrightCommandContext } from "../../testkit/browser/context.js";
import { HostedWaitError } from "../../testkit/browser/hostedHarness.js";
import { runHostedReconnectVolumeBenchmark, runHostedScaleBenchmark } from "./hosted.js";
import {
  readHostedReconnectVolumeBenchOptions,
  readHostedScaleBenchOptions,
  resolveBenchOutPath,
} from "./options.js";
import { hostedReconnectVolumeBenchOutPath, hostedScaleBenchOutPath } from "./paths.js";
import type { HostedReconnectVolumeBenchOptions, HostedScaleBenchOptions } from "./types.js";

export const hostedCommands = {
  embeddedHostedScaleBenchmark: async (commandContext: unknown, options: HostedScaleBenchOptions) =>
    await runHostedBenchmark(
      commandContext,
      options,
      readHostedScaleBenchOptions,
      "hosted-scale",
      hostedScaleBenchOutPath,
      "hosted-scale-failure",
      runHostedScaleBenchmark,
    ),
  embeddedHostedReconnectVolumeBenchmark: async (
    commandContext: unknown,
    options: HostedReconnectVolumeBenchOptions,
  ) =>
    await runHostedBenchmark(
      commandContext,
      options,
      readHostedReconnectVolumeBenchOptions,
      "hosted-reconnect-volume",
      hostedReconnectVolumeBenchOutPath,
      "hosted-reconnect-volume-failure",
      runHostedReconnectVolumeBenchmark,
    ),
};

async function runHostedBenchmark<Options extends { out?: string }, Report>(
  commandContext: unknown,
  options: Options,
  readOptions: (options: Options) => Options,
  query: string,
  defaultOutPath: string,
  failureKind: string,
  runBenchmark: (
    context: PlaywrightCommandContext,
    pageUrl: string,
    browserUrl: string,
    options: Options,
  ) => Promise<Report>,
): Promise<{ outPath: string; report: Report }> {
  const context = commandContext as PlaywrightCommandContext;
  const benchOptions = readOptions(options);
  const browserUrl = `/@fs${browserDistPath}?${query}=${getTimerTime()}`;
  const pageUrl = new URL("/__convex_embedded_page", context.page.url()).toString();
  const outPath = resolveBenchOutPath(benchOptions.out, defaultOutPath);
  mkdirSync(path.dirname(outPath), { recursive: true });
  try {
    const report = await runBenchmark(context, pageUrl, browserUrl, benchOptions);
    writeFileSync(outPath, `${JSON.stringify(report, null, 2)}\n`, "utf8");
    return { outPath, report };
  } catch (error) {
    writeFileSync(
      outPath,
      `${JSON.stringify(
        {
          error: error instanceof Error ? `${error.name}: ${error.message}` : String(error),
          generatedAt: new Date().toISOString(),
          kind: failureKind,
          ...(error instanceof HostedWaitError ? { lastState: error.lastState } : {}),
          stack: error instanceof Error ? error.stack : undefined,
        },
        null,
        2,
      )}\n`,
      "utf8",
    );
    throw error;
  }
}
