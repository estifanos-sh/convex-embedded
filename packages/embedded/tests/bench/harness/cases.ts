import { test } from "vitest";

import { nodeBenchOptions } from "./node.js";
import type { ReadCacheStats } from "../../../src/storage/cache";

/**
 * One measured scenario. `run` is the timed unit; everything else is per-scenario lifecycle that
 * tinybench never times.
 */
export interface BenchCase {
  close?: () => Promise<void> | void;
  readCacheStats?: () => ReadCacheStats;
  run: () => unknown;
}

const options = nodeBenchOptions();

/**
 * `time: 0` pins tinybench to exactly `iterations` samples. The scenarios precompute per-iteration
 * inputs, so a duration-bounded loop would silently recycle ids and turn an insert into an overwrite.
 */
const tuning = {
  iterations: options.iterations,
  time: 0,
  warmupIterations: options.warmups,
  warmupTime: 0,
} as const;

/** Each scenario is one test that opens its harness, measures it, and closes it before the next. */
export function benchScenario(name: string, create: () => Promise<BenchCase>): void {
  test(name, async ({ bench }) => {
    const benchCase = await create();
    let startHeap = 0;
    let startStats: ReadCacheStats | undefined;
    try {
      await bench(
        name,
        {
          beforeAll: (mode) => {
            if (mode !== "run") return;
            startStats = benchCase.readCacheStats?.();
            startHeap = process.memoryUsage().heapUsed;
          },
          afterAll: (mode) => {
            if (mode !== "run") return;
            reportDiagnostics(name, benchCase, startHeap, startStats);
          },
        },
        async () => {
          await benchCase.run();
        },
      ).run(tuning);
    } finally {
      await benchCase.close?.();
    }
  });
}

function reportDiagnostics(
  name: string,
  benchCase: BenchCase,
  startHeap: number,
  startStats: ReadCacheStats | undefined,
): void {
  const parts = [`heap=${formatKib(process.memoryUsage().heapUsed - startHeap)}KiB`];
  const endStats = benchCase.readCacheStats?.();
  if (startStats && endStats) {
    parts.push(
      `cache=${sumStats(endStats.hits) - sumStats(startStats.hits)}/${sumStats(endStats.misses) - sumStats(startStats.misses)}`,
      `cacheBytes=${endStats.bytes}`,
    );
  }
  console.log(`  diag ${name}: ${parts.join(" ")}`);
}

function formatKib(bytes: number): string {
  return (bytes / 1024).toFixed(1);
}

function sumStats(stats: Record<string, number>): number {
  return Object.values(stats).reduce((total, value) => total + value, 0);
}
