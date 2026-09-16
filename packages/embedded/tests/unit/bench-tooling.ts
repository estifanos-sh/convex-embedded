import { describe, expect, test, vi } from "vitest";

import { benchEnv, benchValue, usesNativeLayers } from "../bench/commands/args.js";
import {
  readBrowserLatencyBenchOptions,
  readBrowserStartupBenchOptions,
} from "../bench/harness/options";
import { summarizeBenchSamples } from "../bench/harness/stats.js";
import { median, trialAggregate, trialRead } from "../bench/harness/trials.js";

describe("benchmark trials", () => {
  test("summarizes browser benchmark samples from the statistics module", () => {
    expect(summarizeBenchSamples([1, 2, 3])).toMatchObject({
      max: 3,
      mean: 2,
      min: 1,
      p50: 2,
      samples: 3,
    });
  });

  test("uses the conventional midpoint and rejects an empty sample set", () => {
    expect(median([3, 1, 2])).toBe(2);
    expect(median([4, 1, 2, 3])).toBe(2.5);
    expect(() => median([])).toThrow("Cannot calculate a median");
  });

  test("uses medians of independent trials for gates and retains pooled diagnostics", () => {
    const aggregate = trialAggregate([
      measurement([1, 1, 1, 1, 2], { cacheHits: 2, phaseMeanMs: { commitMs: 1 } }),
      measurement([10, 10, 10, 10, 20], { cacheHits: 20, phaseMeanMs: { commitMs: 10 } }),
      measurement([2, 2, 2, 2, 3], { cacheHits: 3, phaseMeanMs: { commitMs: 2 } }),
    ]);

    expect(aggregate.metrics.p95Ms).toBe(3);
    expect(aggregate.metrics.cacheHits).toBe(3);
    expect(aggregate.metrics.phaseMeanMs).toEqual({ commitMs: 2 });
    expect(aggregate.metrics.samplesMs).toHaveLength(15);
    expect(aggregate.aggregate).toMatchObject({ count: 3, method: "median-per-trial" });
    expect(aggregate.aggregate.runs.map((run) => run.p95Ms)).toEqual([2, 20, 3]);
    expect(aggregate.aggregate.runs[0]).not.toHaveProperty("samplesMs");
    expect(aggregate.aggregate.pooled).toMatchObject({ p95Ms: 20, samples: 15 });
  });

  test("uses the conventional midpoint for an even number of trials", () => {
    const aggregate = trialAggregate([measurement([1, 1]), measurement([3, 3])]);

    expect(aggregate.metrics.meanMs).toBe(2);
    expect(aggregate.metrics.medianMs).toBe(2);
    expect(aggregate.metrics.p95Ms).toBe(2);
    expect(aggregate.metrics.hz).toBeCloseTo((1_000 + 1_000 / 3) / 2);
  });

  test("requires a nonempty, valid sample set", () => {
    expect(() => trialRead([])).toThrow("at least one sample");
    expect(() => trialRead([1, -1])).toThrow("finite, non-negative");
  });
});

describe("benchmark arguments", () => {
  test.each([
    "all",
    "native",
    "adapter",
    "binding",
    "client",
    "runtime-cold",
    "runtime-hot",
    "runtime-insert",
    "memory,binding",
    " memory , runtime-hot ",
  ])("prepares native artifacts for %s", (layer) => {
    expect(usesNativeLayers(["--layer", layer])).toBe(true);
  });

  test("prepares default artifacts and leaves memory-only runs build-free", () => {
    expect(usesNativeLayers([])).toBe(true);
    expect(usesNativeLayers(["--layer", "memory"])).toBe(false);
    expect(usesNativeLayers(["--layer", " memory , memory "])).toBe(false);
  });

  test("preserves zero warmups when the environment has no valid override", () => {
    vi.stubEnv("EMBEDDED_BROWSER_BENCH_WARMUPS", "invalid");
    const startup = { iterations: 1, warmups: 0 };
    const latency = {
      ...startup,
      latencyP99BudgetMs: 100,
      profile: "smoke" as const,
      rowCounts: [0],
      tabs: ["one" as const],
    };
    try {
      expect(readBrowserStartupBenchOptions(startup).warmups).toBe(0);
      expect(readBrowserLatencyBenchOptions(latency).warmups).toBe(0);
      vi.stubEnv("EMBEDDED_BROWSER_BENCH_WARMUPS", "2");
      expect(readBrowserStartupBenchOptions(startup).warmups).toBe(2);
      expect(readBrowserLatencyBenchOptions(latency).warmups).toBe(2);
    } finally {
      vi.unstubAllEnvs();
    }
  });

  test("forwards repeated-trial configuration without mutating its source environment", () => {
    const source = { EXISTING: "value", NODE_ENV: "test" };
    const env = benchEnv(["--layer", "runtime-hot", "--trials", "3", "--warmups", "20"], source);

    expect(env).toMatchObject({
      EMBEDDED_BENCH_LAYER: "runtime-hot",
      EMBEDDED_BENCH_TRIALS: "3",
      EMBEDDED_BENCH_WARMUPS: "20",
      EXISTING: "value",
      NODE_ENV: "test",
    });
    expect(source).toEqual({ EXISTING: "value", NODE_ENV: "test" });
    expect(benchValue(["--trials", "3"], "--trials")).toBe("3");
    expect(() => benchEnv(["--trials"], { NODE_ENV: "test" })).toThrow("--trials requires a value");
  });
});

function measurement(
  samplesMs: readonly number[],
  extra: {
    cacheHits?: number;
    phaseMeanMs?: Partial<Record<string, number>>;
  } = {},
) {
  return { ...trialRead(samplesMs), samplesMs, ...extra };
}
