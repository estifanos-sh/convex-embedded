import type { BrowserScaleBenchSample } from "./types.js";

export interface BenchStats {
  max: number;
  mean: number;
  min: number;
  p50: number;
  p90: number;
  /** Collapses to `max` below ~100 samples, so read it with the sample count. */
  p99: number;
}

function percentile(sorted: readonly number[], percent: number): number {
  return sorted[Math.min(sorted.length - 1, Math.ceil(sorted.length * percent) - 1)] ?? 0;
}

function summarizeSorted(sorted: readonly number[]): BenchStats {
  const sum = sorted.reduce((total, value) => total + value, 0);
  return {
    max: sorted[sorted.length - 1] ?? 0,
    mean: sum / Math.max(1, sorted.length),
    min: sorted[0] ?? 0,
    p50: percentile(sorted, 0.5),
    p90: percentile(sorted, 0.9),
    p99: percentile(sorted, 0.99),
  };
}

export function summarizeBenchStats(values: readonly number[]): BenchStats {
  return summarizeSorted([...values].sort((a, b) => a - b));
}

export function summarizeBenchSamples(values: readonly number[]): BrowserScaleBenchSample {
  const sorted = [...values].sort((a, b) => a - b);
  return {
    ...summarizeSorted(sorted),
    p95: percentile(sorted, 0.95),
    samples: values.length,
  };
}
