import { mkdir, writeFile } from "node:fs/promises";
import { dirname } from "node:path";

import type { BrowserContext, Page } from "playwright";

/** The Playwright context vitest hands a browser command, which its command API types as unknown. */
function playwright(value: unknown): { context: BrowserContext; page: Page } {
  return value as { context: BrowserContext; page: Page };
}

const CATEGORIES = [
  "devtools.timeline",
  "v8.execute",
  "disabled-by-default-devtools.timeline",
  "disabled-by-default-v8.cpu_profiler",
  // Samples every 100 µs instead of every millisecond, so a stage of one small operation shows.
  "disabled-by-default-v8.cpu_profiler.hires",
];

/** The bench's node-side commands: its report, and a Chromium trace around one workload. */
export const linearCommands = {
  linearTraceStart: async (commandContext: unknown, path: string): Promise<boolean> => {
    const { context, page } = playwright(commandContext);
    const browser = context.browser();
    if (browser === null || browser.browserType().name() !== "chromium") return false;
    await browser.startTracing(page, { path, categories: CATEGORIES });
    return true;
  },
  /** Writes a report anywhere the tool names, which the browser's own file command refuses. */
  linearReportWrite: async (
    _commandContext: unknown,
    path: string,
    text: string,
  ): Promise<void> => {
    await mkdir(dirname(path), { recursive: true });
    await writeFile(path, text);
  },
  linearTraceStop: async (commandContext: unknown): Promise<void> => {
    await playwright(commandContext).context.browser()?.stopTracing();
  },
};
