import { expect, test } from "vitest";
import { commands } from "vitest/browser";

declare const __CONVEX_EMBEDDED_BROWSER_BENCH__: boolean;
declare const __CONVEX_EMBEDDED_BROWSER_BENCH_ITERATIONS__: number;
declare const __CONVEX_EMBEDDED_BROWSER_BENCH_OUT__: string | undefined;
declare const __CONVEX_EMBEDDED_BROWSER_BENCH_PROFILE__: "full" | "smoke";
declare const __CONVEX_EMBEDDED_BROWSER_BENCH_ROWS__: number[];
declare const __CONVEX_EMBEDDED_BROWSER_BENCH_STARTUP__: boolean;
declare const __CONVEX_EMBEDDED_BROWSER_BENCH_TABS__: Array<"one" | "two">;
declare const __CONVEX_EMBEDDED_BROWSER_BENCH_WARMUPS__: number;

test.skipIf(!__CONVEX_EMBEDDED_BROWSER_BENCH__)(
  "benchmarks browser real-world latency matrix",
  async () => {
    const result = await browserCommands().embeddedBrowserLatencyBenchmark({
      iterations: __CONVEX_EMBEDDED_BROWSER_BENCH_ITERATIONS__,
      out: __CONVEX_EMBEDDED_BROWSER_BENCH_OUT__,
      profile: __CONVEX_EMBEDDED_BROWSER_BENCH_PROFILE__,
      rowCounts: __CONVEX_EMBEDDED_BROWSER_BENCH_ROWS__,
      tabs: __CONVEX_EMBEDDED_BROWSER_BENCH_TABS__,
      warmups: __CONVEX_EMBEDDED_BROWSER_BENCH_WARMUPS__,
    });
    mark("browser real-world benchmark", {
      outPath: result.outPath,
      results: result.report.results.map((entry) => ({
        commitP99: entry.summaries.commitMs.p99,
        devtoolsOpen: entry.devtoolsOpen,
        envelopeP90: entry.summaries.envelopeMs.p90,
        measuredP50: entry.summaries.measuredMs.p50,
        measuredP99: entry.summaries.measuredMs.p99,
        observedRows: entry.observedRows,
        outsideRuntimeP90: entry.summaries.outsideRuntimeMs.p90,
        rowCount: entry.rowCount,
        samples: entry.samples.length,
        suspicious: entry.suspicious,
        tabs: entry.tabs,
        totalRuntimeP90: entry.summaries.totalRuntimeMs.p90,
        watchActive: entry.watchActive,
      })),
    });

    expect(result.report.results.length).toBeGreaterThan(0);
    for (const entry of result.report.results) {
      expect(entry.samples).toHaveLength(__CONVEX_EMBEDDED_BROWSER_BENCH_ITERATIONS__);
      expect(Number.isFinite(entry.summaries.envelopeMs.p90)).toBe(true);
      expect(Number.isFinite(entry.summaries.totalRuntimeMs.p90)).toBe(true);
    }
    const latencyRegressions = result.report.results.flatMap((entry) =>
      entry.suspicious.map(
        (message) =>
          `${entry.tabs} rows=${entry.rowCount} watch=${entry.watchActive} devtools=${entry.devtoolsOpen}: ${message}`,
      ),
    );
    expect(latencyRegressions).toEqual([]);
  },
  300_000,
);

test.skipIf(!__CONVEX_EMBEDDED_BROWSER_BENCH_STARTUP__)(
  "benchmarks browser startup and attach lifecycle",
  async () => {
    const result = await browserCommands().embeddedBrowserStartupBenchmark({
      iterations: __CONVEX_EMBEDDED_BROWSER_BENCH_ITERATIONS__,
      out: __CONVEX_EMBEDDED_BROWSER_BENCH_OUT__,
      warmups: __CONVEX_EMBEDDED_BROWSER_BENCH_WARMUPS__,
    });
    mark("browser startup benchmark", {
      outPath: result.outPath,
      results: result.report.results.map((entry) => ({
        firstQueryP90: entry.summaries.firstQueryMs.p90,
        importP90: entry.summaries.importMs.p90,
        leaderReadyMs: entry.leaderReadyMs,
        operation: entry.operation,
        openSetupP90: entry.summaries.openSetupMs.p90,
        readyQueryP90: entry.summaries.readyQueryMs.p90,
        storeOpenP90: entry.summaries.storeOpenMs.p90,
        totalP90: entry.summaries.totalMs.p90,
        wasmInstantiateP90: entry.summaries.wasmInstantiateMs.p90,
        wasmLoadP90: entry.summaries.wasmLoadMs.p90,
      })),
    });
    expect(result.report.results.map((entry) => entry.operation)).toEqual([
      "cold",
      "reopen",
      "attach",
    ]);
    for (const entry of result.report.results) {
      expect(entry.samples).toHaveLength(__CONVEX_EMBEDDED_BROWSER_BENCH_ITERATIONS__);
      expect(Number.isFinite(entry.summaries.firstQueryMs.p90)).toBe(true);
      expect(Number.isFinite(entry.summaries.importMs.p90)).toBe(true);
      expect(Number.isFinite(entry.summaries.openSetupMs.p90)).toBe(true);
      expect(Number.isFinite(entry.summaries.readyQueryMs.p90)).toBe(true);
      expect(Number.isFinite(entry.summaries.storeOpenMs.p90)).toBe(true);
      expect(Number.isFinite(entry.summaries.storeSetupMs.p90)).toBe(true);
      expect(Number.isFinite(entry.summaries.totalMs.p90)).toBe(true);
      expect(Number.isFinite(entry.summaries.wasmInstantiateMs.p90)).toBe(true);
      expect(Number.isFinite(entry.summaries.wasmLoadMs.p90)).toBe(true);
    }
  },
  300_000,
);

function browserCommands() {
  return commands as unknown as {
    embeddedBrowserLatencyBenchmark(options: BrowserLatencyBenchOptions): Promise<{
      outPath: string;
      report: BrowserLatencyBenchReport;
    }>;
    embeddedBrowserStartupBenchmark(options: BrowserStartupBenchOptions): Promise<{
      outPath: string;
      report: BrowserStartupBenchReport;
    }>;
  };
}

function mark(phase: string, detail: unknown): void {
  console.log(`[embedded browser benchmark] ${phase}`, detail);
}

interface BrowserLatencyBenchOptions {
  iterations: number;
  out?: string;
  profile: "full" | "smoke";
  rowCounts: number[];
  tabs: Array<"one" | "two">;
  warmups: number;
}

interface BrowserStartupBenchOptions {
  iterations: number;
  out?: string;
  warmups: number;
}

interface BrowserLatencyBenchReport {
  latencyP99BudgetMs: number;
  results: Array<{
    devtoolsOpen: boolean;
    observedRows: number;
    rowCount: number;
    samples: unknown[];
    summaries: {
      commitMs: { p99: number };
      envelopeMs: { p90: number };
      measuredMs: { p50: number; p99: number };
      outsideRuntimeMs: { p90: number };
      totalRuntimeMs: { p90: number };
    };
    suspicious: string[];
    tabs: "one" | "two";
    watchActive: boolean;
  }>;
}

interface BrowserStartupBenchReport {
  results: Array<{
    leaderReadyMs?: number;
    operation: "attach" | "cold" | "reopen";
    samples: unknown[];
    summaries: {
      firstQueryMs: { p90: number };
      importMs: { p90: number };
      openSetupMs: { p90: number };
      readyQueryMs: { p90: number };
      storeOpenMs: { p90: number };
      storeSetupMs: { p90: number };
      totalMs: { p90: number };
      wasmInstantiateMs: { p90: number };
      wasmLoadMs: { p90: number };
    };
  }>;
}
