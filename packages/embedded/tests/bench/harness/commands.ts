import { browserDistPath } from "../../config/paths.js";
import { mkdirSync, writeFileSync } from "node:fs";
import path from "node:path";

import { getTimerTime } from "../../../src/lib/time.js";
import {
  runHostedDocumentsSync,
  runHostedReconnectVolumeBenchmark,
  runHostedScaleBenchmark,
} from "./hosted.js";
import {
  readHostedReconnectVolumeBenchOptions,
  readHostedScaleBenchOptions,
  resolveBenchOutPath,
} from "./options.js";
import { hostedReconnectVolumeBenchOutPath, hostedScaleBenchOutPath } from "./paths.js";
import { HostedWaitError } from "./types.js";
import type {
  HostedDocumentsSyncOptions,
  HostedDocumentsSyncResult,
  HostedReconnectVolumeBenchOptions,
  HostedScaleBenchOptions,
  PlaywrightCommandContext,
} from "./types.js";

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
  embeddedHostedDocumentsSync: async (
    commandContext: unknown,
    options: HostedDocumentsSyncOptions,
  ): Promise<HostedDocumentsSyncCommandResult> => {
    const context = commandContext as PlaywrightCommandContext;
    const browserUrl = `/@fs${browserDistPath}?hosted=${getTimerTime()}`;
    const pageUrl = new URL("/__convex_embedded_page", context.page.url()).toString();
    try {
      return {
        ok: true,
        result: await runHostedDocumentsSync(context, pageUrl, browserUrl, options),
      };
    } catch (error) {
      return {
        error: {
          message: error instanceof Error ? error.message : String(error),
          name: error instanceof Error ? error.name : "Error",
          ...(error instanceof HostedWaitError ? { lastState: error.lastState } : {}),
        },
        ok: false,
      };
    }
  },
};

export type HostedDocumentsSyncCommandResult =
  | { ok: true; result: HostedDocumentsSyncResult }
  | {
      error: { lastState?: unknown; message: string; name: string };
      ok: false;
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
