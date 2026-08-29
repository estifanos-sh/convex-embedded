import { bench } from "vitest";

import { nodeBenchOptions } from "./node.js";
import type { ReadCacheStats } from "../../../src/storage/binding";

/**
 * One measured scenario. `run` is the timed unit; everything else is per-scenario lifecycle that
 * tinybench never times.
 */
export interface BenchCase {
  close?: () => Promise<void> | void;
  phases?: { means(): Partial<Record<string, number>> | undefined; reset(): void };
  readCacheStats?: () => ReadCacheStats;
  run: () => unknown;
}

const options = nodeBenchOptions();

/**
 * Benchmark mode runs no suite hooks and never awaits `teardown`, so a scenario's harness is built
 * in the awaited `setup` of its own warmup phase and released by the next scenario's setup. Runs are
 * strictly serial, so at most one harness is ever open.
 */
let live: BenchCase | undefined;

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

export function benchScenario(name: string, create: () => Promise<BenchCase>): void {
  let startHeap = 0;
  let startStats: ReadCacheStats | undefined;

  bench(
    name,
    async () => {
      await live!.run();
    },
    {
      ...tuning,
      setup: async (_task, mode) => {
        if (mode === "warmup") {
          await releaseLive();
          live = await create();
          return;
        }
        live!.phases?.reset();
        startStats = live!.readCacheStats?.();
        startHeap = process.memoryUsage().heapUsed;
      },
      teardown: (_task, mode) => {
        if (mode !== "run") return;
        reportDiagnostics(name, live!, startHeap, startStats);
      },
    },
  );
}

async function releaseLive(): Promise<void> {
  const previous = live;
  live = undefined;
  await previous?.close?.();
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
  const phases = benchCase.phases?.means();
  if (phases) {
    for (const phase of Object.keys(phases)) {
      if (phase === "totalMs") continue;
      parts.push(`${phase.replace(/Ms$/, "")}=${(phases[phase] ?? 0).toFixed(4)}ms`);
    }
  }
  console.log(`  diag ${name}: ${parts.join(" ")}`);
}

function formatKib(bytes: number): string {
  return (bytes / 1024).toFixed(1);
}

function sumStats(stats: Record<string, number>): number {
  return Object.values(stats).reduce((total, value) => total + value, 0);
}
