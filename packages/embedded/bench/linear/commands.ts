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
  /**
   * The page's agent cluster, its iframes and workers included, as Chromium measures it, or null
   * where it cannot: the measurement is only available to a cross-origin isolated top-level frame,
   * and the race runs in an iframe of the test page, so it is taken from the page itself.
   */
  linearMemory: async (commandContext: unknown): Promise<number | null> =>
    playwright(commandContext).page.evaluate(async () => {
      const measure: unknown = Reflect.get(performance, "measureUserAgentSpecificMemory");
      if (!globalThis.crossOriginIsolated || typeof measure !== "function") return null;
      try {
        const measured: unknown = await Reflect.apply(measure, performance, []);
        const bytes: unknown = Reflect.get(Object(measured), "bytes");
        return typeof bytes === "number" ? bytes : null;
      } catch {
        return null;
      }
    }),
  /** The version of the browser Playwright launched. */
  linearBrowser: async (commandContext: unknown): Promise<string> =>
    playwright(commandContext).context.browser()?.version() ?? "unknown",
  linearTraceStop: async (commandContext: unknown): Promise<void> => {
    await playwright(commandContext).context.browser()?.stopTracing();
  },
};
