import type { PlaywrightCommandContext } from "../../testkit/browser/context.js";
import { disposeBrowserPages } from "../../testkit/browser/page.js";
import { installBrowserBenchPage } from "./page.js";
import { browserLatencyScenarios } from "./options.js";
import type {
  BrowserLatencyBenchOptions,
  BrowserLatencyBenchReport,
  BrowserLatencyBenchResult,
  BrowserLatencyBenchScenario,
} from "./types.js";

export async function runBrowserLatencyBenchmark(
  commandContext: PlaywrightCommandContext,
  pageUrl: string,
  browserUrl: string,
  options: BrowserLatencyBenchOptions,
): Promise<BrowserLatencyBenchReport> {
  const results: BrowserLatencyBenchResult[] = [];
  const scenarios = browserLatencyScenarios(options);
  const browser = commandContext.context.browser();

  for (const scenario of scenarios) {
    const scenarioContext = browser ? await browser.newContext() : commandContext.context;
    const pages: import("playwright").Page[] = [];
    try {
      const pageA = await scenarioContext.newPage();
      pages.push(pageA);
      await installBrowserBenchPage(pageA, pageUrl, browserUrl, scenario, "primary");
      if (scenario.tabs === "two") {
        const pageB = await scenarioContext.newPage();
        pages.push(pageB);
        await installBrowserBenchPage(pageB, pageUrl, browserUrl, scenario, "secondary");
      }
      results.push(
        await pageA.evaluate(
          async ({ iterations, latencyP99BudgetMs, scenario, warmups }) => {
            const bench = (
              globalThis as typeof globalThis & {
                __embeddedBrowserBench: {
                  run(
                    scenario: BrowserLatencyBenchScenario,
                    iterations: number,
                    warmups: number,
                    latencyP99BudgetMs: number,
                  ): Promise<BrowserLatencyBenchResult>;
                };
              }
            ).__embeddedBrowserBench;
            return await bench.run(scenario, iterations, warmups, latencyP99BudgetMs);
          },
          {
            iterations: options.iterations,
            latencyP99BudgetMs: options.latencyP99BudgetMs,
            scenario,
            warmups: options.warmups,
          },
        ),
      );
    } finally {
      await disposeBrowserPages(pages, async (page) =>
        page.evaluate(async () => {
          await (
            globalThis as typeof globalThis & {
              __embeddedBrowserBenchDispose?: () => Promise<void>;
            }
          ).__embeddedBrowserBenchDispose?.();
        }),
      );
      if (scenarioContext !== commandContext.context) await scenarioContext.close();
    }
  }

  return {
    browser: "chromium",
    generatedAt: new Date().toISOString(),
    iterations: options.iterations,
    latencyP99BudgetMs: options.latencyP99BudgetMs,
    notes: [
      "remote is disabled for all scenarios",
      "each scenario uses a fresh Playwright BrowserContext when available",
      "browserUrl includes a cache-busting query, but Vite optimized dependency caching may still affect import/setup outside the measured window",
      "each seeded row is verified by id before timing; list/watch queries use the demo API limit of 64",
      "observedRows counts the bounded metadata list, up to 64 rows; writes create metadata and a title with an empty document body",
      "measured mutation latency is the public browser client promise; totalRuntimeMs is worker runtime timing reported by embedded diagnostics",
      `browser latency gate fails when measured p99 exceeds ${options.latencyP99BudgetMs}ms`,
    ],
    profile: options.profile,
    results,
    rowCounts: options.rowCounts,
    tabs: options.tabs,
    warmups: options.warmups,
  };
}
